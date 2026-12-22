//! Какая часть переписки уходит в модель.
//!
//! llama.cpp не перечитывает начало запроса, если оно не изменилось. Поэтому
//! переписка только дописывается в конец, а сжимается редко и сразу с запасом.
use crate::storage::{ChatMessage, ChatThread, Outcome, Role};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Window {
    /// С какого сообщения начинается видимая моделью переписка.
    pub start: usize,
    /// До какого сообщения результаты инструментов показаны кратко.
    pub brief: usize,
    /// До какого сообщения шаги текущей задачи заменены списком.
    pub steps: usize,
}

/// Столько символов «стоит» картинка при оценке размера.
const IMAGE: usize = 3_000;
const BRIEF: usize = 300;
/// Старые снимки экрана врут о текущем состоянии и занимают больше всего места.
const FRESH: usize = 3;
const PICTURES: usize = 4;
/// Без этой строки маленькие модели ищут приложенную картинку инструментами.
const SEEN: &str = "[Пользователь приложил картинку, ты её уже видишь. Инструменты для неё не нужны.]";

/// Дата стоит у сообщения, а не в инструкциях: иначе каждую полночь модели
/// пришлось бы перечитывать их заново.
fn today(message: &ChatMessage) -> String {
    let day = message.created_at.with_timezone(&chrono::Local).date_naive();
    const NAMES: [&str; 7] =
        ["понедельник", "вторник", "среда", "четверг", "пятница", "суббота", "воскресенье"];
    let name = NAMES[chrono::Datelike::weekday(&day).num_days_from_monday() as usize];
    format!("[Сегодня {}, {name}]", day.format("%d.%m.%Y"))
}

/// Маленькая модель иначе начинает задачу заново или бросает её.
const ADDED: &str = "[Пользователь дописал это, пока ты работал. Учти и продолжай с того места, где остановился. Сделанное не повторяй.]";

/// С какого сообщения началась текущая задача. Правки посреди работы — её часть.
fn task(messages: &[ChatMessage]) -> usize {
    messages.iter().rposition(|m| m.role == Role::User && !m.added).unwrap_or(0)
}

/// Номера, начиная с которых содержимое ещё показывается. Сдвигаются пачками,
/// чтобы не менять начало запроса на каждом шаге.
fn recent(indexes: Vec<usize>, keep: usize) -> usize {
    let cut = indexes.len().saturating_sub(1) / keep * keep;
    indexes.get(cut).copied().unwrap_or(0)
}

/// Задача пользователя одной строкой, вместе с правками.
pub fn goal(messages: &[ChatMessage]) -> String {
    let asks: Vec<_> = messages[task(messages).min(messages.len())..]
        .iter()
        .filter(|m| m.role == Role::User && !m.content.trim().is_empty())
        .map(|m| line(&m.content, 300))
        .collect();
    format!("«{}»", asks.join(" / "))
}

fn line(text: &str, longest: usize) -> String {
    crate::text::clip(&text.split_whitespace().collect::<Vec<_>>().join(" "), longest)
}

impl Window {
    /// Освобождает место. false — сжимать больше нечего.
    fn squeeze(&mut self, messages: &[ChatMessage]) -> bool {
        let current = task(messages);
        let results: Vec<_> = (self.start..messages.len())
            .filter(|i| messages[*i].role == Role::Tool)
            .collect();
        let brief = results.len().checked_sub(2).map_or(0, |i| results[i]);
        if brief > self.brief {
            self.brief = brief;
            return true;
        }
        if self.start < current {
            self.start = (self.start + 1..=current)
                .find(|i| messages[*i].role == Role::User)
                .unwrap_or(current);
            return true;
        }
        // Шаг — ответ модели вместе с результатами. Последние два не трогаем.
        let steps: Vec<_> = (current + 1..messages.len())
            .filter(|i| messages[*i].role == Role::Assistant && !messages[*i].calls.is_empty())
            .collect();
        let next = steps.iter().copied().find(|i| *i > self.steps.max(current + 1));
        if let Some(next) = next
            && steps.len() > 2
            && next <= steps[steps.len() - 2]
        {
            self.steps = next;
            return true;
        }
        false
    }

    /// Держит размер переписки в пределах `limit` символов. Если не помещается,
    /// сжимает сразу до 60%, чтобы следующие шаги снова шли из кэша.
    pub fn fit(&mut self, chat: &ChatThread, limit: usize) {
        let count = chat.messages.len();
        if self.start > count || self.brief > count || self.steps > count {
            *self = Self::default();
        }
        if self.size(chat) > limit {
            while self.size(chat) > limit * 3 / 5 && self.squeeze(&chat.messages) {}
        }
    }

    fn size(&self, chat: &ChatThread) -> usize {
        self.render(chat, usize::MAX, &mut |_| Some(String::new())).iter().map(measure).sum()
    }

    /// Сообщения в формате сервера. `load` возвращает картинку как data URL.
    /// Слишком длинный текст пользователя сокращается до `longest` символов.
    pub fn render(
        &self,
        chat: &ChatThread,
        longest: usize,
        load: &mut dyn FnMut(&str) -> Option<String>,
    ) -> Vec<Value> {
        let all = &chat.messages;
        let current = task(all);
        let of = |f: &dyn Fn(&ChatMessage) -> bool| {
            (self.start..all.len()).filter(|i| f(&all[*i])).collect::<Vec<_>>()
        };
        let fresh =
            recent(of(&|m| m.tool.as_ref().is_some_and(|t| t.observation)), FRESH);
        let pictured = recent(of(&|m| m.role == Role::User && !m.images.is_empty()), PICTURES);
        let mut out: Vec<Value> = Vec::new();
        // Вызовы без результата: приложение закрыли посреди работы.
        let mut open: Vec<String> = Vec::new();
        let close = |out: &mut Vec<Value>, open: &mut Vec<String>| {
            for id in open.drain(..) {
                out.push(json!({"role":"tool","tool_call_id":id,"content":"Не выполнено."}));
            }
        };
        let mut known = HashSet::new();
        let mut date = String::new();
        for (i, m) in all.iter().enumerate().skip(self.start) {
            if i > current && i < self.steps && m.role != Role::User {
                continue;
            }
            match m.role {
                Role::User => {
                    close(&mut out, &mut open);
                    let mut text = crate::text::clip_middle(&m.content, longest);
                    if m.added {
                        text = format!("{ADDED}\n\n{text}");
                    }
                    if i == self.start && i > 0 {
                        text = format!("{}\n\n{text}", forgotten(&all[..i]));
                    }
                    if i == current && self.steps > current {
                        text.push_str(&done(&all[current..self.steps]));
                    }
                    let day = today(m);
                    if day != date {
                        text = format!("{day}\n\n{text}");
                        date = day;
                    }
                    let images: Vec<_> = m
                        .images
                        .iter()
                        .filter(|_| i >= pictured)
                        .filter_map(|name| load(name))
                        .collect();
                    if !m.images.is_empty() && images.is_empty() {
                        text.push_str("\n[К сообщению была приложена картинка, сейчас она не видна]");
                    } else if !images.is_empty() {
                        text = format!("{SEEN}\n\n{text}");
                    }
                    push_user(&mut out, text, images);
                }
                Role::Assistant if !m.is_blank() => {
                    close(&mut out, &mut open);
                    let mut v = json!({"role":"assistant","content":m.content});
                    if i > current && !m.thinking.is_empty() {
                        v["reasoning_content"] = json!(m.thinking);
                    }
                    if !m.calls.is_empty() {
                        v["tool_calls"] = m
                            .calls
                            .iter()
                            .map(|c| {
                                open.push(c.id.clone());
                                known.insert(c.id.clone());
                                json!({"id":c.id,"type":"function",
                                    "function":{"name":c.name,"arguments":valid(&c.arguments)}})
                            })
                            .collect();
                    }
                    out.push(v);
                }
                Role::Tool => {
                    let Some(result) = &m.tool else { continue };
                    if !known.contains(&result.call_id) {
                        continue;
                    }
                    open.retain(|id| *id != result.call_id);
                    let stale = result.observation && i < fresh;
                    let text = if stale {
                        "[старый снимок убран, при необходимости посмотри заново]".to_owned()
                    } else if i < self.brief {
                        crate::text::clip(&m.content, BRIEF)
                    } else {
                        m.content.clone()
                    };
                    let image =
                        m.images.first().filter(|_| !stale && i >= self.brief).and_then(|n| load(n));
                    let content = match image {
                        Some(url) => json!([{"type":"text","text":text},
                            {"type":"image_url","image_url":{"url":url}}]),
                        None => json!(text),
                    };
                    out.push(
                        json!({"role":"tool","tool_call_id":result.call_id,"content":content}),
                    );
                }
                // Служебные записи прошлых версий и пустые ответы.
                _ => (),
            }
        }
        close(&mut out, &mut open);
        out
    }
}

/// Шаблоны моделей ждут правильный JSON даже в неудачных вызовах.
fn valid(arguments: &str) -> &str {
    if serde_json::from_str::<Value>(arguments).is_ok_and(|v| v.is_object()) {
        arguments
    } else {
        "{}"
    }
}

/// Два сообщения пользователя подряд часть моделей не принимает.
fn push_user(out: &mut Vec<Value>, text: String, images: Vec<String>) {
    let mut parts = vec![json!({"type":"text","text":text})];
    parts.extend(images.into_iter().map(|u| json!({"type":"image_url","image_url":{"url":u}})));
    if let Some(last) = out.last_mut().filter(|v| v["role"] == "user") {
        let mut before = match last["content"].take() {
            Value::Array(parts) => parts,
            text => vec![json!({"type":"text","text":text})],
        };
        before.extend(parts);
        last["content"] = json!(before);
    } else if parts.len() == 1 {
        out.push(json!({"role":"user","content":text}));
    } else {
        out.push(json!({"role":"user","content":parts}));
    }
}

/// Память о том, что не поместилось: просьбы пользователя, а для двух последних
/// ещё и что было сделано и отвечено. Иначе на вопрос «покажи, что собрал» модель
/// начинает искать собственную работу на диске.
fn forgotten(messages: &[ChatMessage]) -> String {
    let starts: Vec<_> = (0..messages.len())
        .filter(|i| messages[*i].role == Role::User && !messages[*i].content.trim().is_empty())
        .collect();
    let mut text = String::from("[Начало разговора не поместилось. Раньше пользователь писал:");
    let skip = starts.len().saturating_sub(12);
    for (n, start) in starts.iter().enumerate().skip(skip) {
        text.push_str(&format!("\n- {}", line(&messages[*start].content, 160)));
        if n + 2 < starts.len() {
            continue;
        }
        let part = &messages[*start..starts.get(n + 1).copied().unwrap_or(messages.len())];
        for step in steps(part, 8, 140) {
            text.push_str(&format!("\n    {step}"));
        }
        let answer = part.iter().rev().find(|m| m.role == Role::Assistant);
        match answer.map(|m| (m.content.trim(), &m.notice)) {
            Some((said, _)) if !said.is_empty() => {
                text.push_str(&format!("\n    Твой ответ: {}", line(said, 300)))
            }
            Some((_, Some(notice))) => text.push_str(&format!("\n    {notice}, ответа не было")),
            _ => (),
        }
    }
    text.push_str("\nВсё, что осталось от прошлого, перечислено здесь. Искать свою переписку в файлах не нужно.]");
    text
}

/// Последние действия и коротко, чем закончились.
fn steps(messages: &[ChatMessage], keep: usize, longest: usize) -> Vec<String> {
    let mut lines: Vec<_> = messages
        .iter()
        .filter_map(|m| m.tool.as_ref().map(|t| (m, t)))
        .map(|(m, t)| {
            let mark = match t.outcome {
                Outcome::Ok => "готово",
                Outcome::Failed => "ошибка",
                Outcome::Denied => "отклонено",
            };
            // Первая строка результата служебная, а снимки окон устаревают.
            let found = m.content.split_once('\n').map_or("", |(_, rest)| rest);
            let found = if t.observation { String::new() } else { line(found, longest) };
            let end = if found.is_empty() { String::new() } else { format!(": {found}") };
            format!("- {} — {mark}{end}", line(&t.title, 140))
        })
        .collect();
    let skip = lines.len().saturating_sub(keep);
    if skip > 0 {
        lines[skip - 1] = format!("- …и ещё действий до этого: {skip}");
        lines.drain(..skip - 1);
    }
    lines
}

fn done(messages: &[ChatMessage]) -> String {
    format!("\n\n[По этой задаче уже сделано:\n{}]", steps(messages, 24, 100).join("\n"))
}

pub fn measure(v: &Value) -> usize {
    match v {
        Value::String(s) => s.chars().count(),
        Value::Array(a) => a.iter().map(measure).sum(),
        Value::Object(o) if o.contains_key("image_url") => IMAGE,
        Value::Object(o) => 12 + o.values().map(measure).sum::<usize>(),
        _ => 4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{ToolCall, ToolResult};

    fn user(text: &str) -> ChatMessage {
        ChatMessage::new(Role::User, text)
    }
    fn answer(text: &str) -> ChatMessage {
        ChatMessage::new(Role::Assistant, text)
    }
    fn step(chat: &mut ChatThread, id: usize, observation: bool, text: &str) {
        let mut call = answer("");
        call.calls.push(ToolCall {
            id: id.to_string(),
            name: "look".into(),
            arguments: "{}".into(),
        });
        chat.push(call);
        let mut result = ChatMessage::new(Role::Tool, text);
        result.tool = Some(ToolResult {
            call_id: id.to_string(),
            title: format!("Шаг {id}"),
            outcome: Outcome::Ok,
            observation,
        });
        if observation {
            result.images.push("shot".into());
        }
        chat.push(result);
    }
    fn show(chat: &ChatThread, w: Window) -> Vec<Value> {
        w.render(chat, usize::MAX, &mut |n| Some(n.to_owned()))
    }

    /// Каждый вызов имеет ровно один результат, и лишних результатов нет.
    fn assert_paired(messages: &[Value]) {
        let mut open = Vec::new();
        for m in messages {
            if m["role"] == "tool" {
                let at = open.iter().position(|id| *id == m["tool_call_id"]).expect("лишний");
                open.remove(at);
            } else {
                assert!(open.is_empty(), "вызов без результата");
                for c in m["tool_calls"].as_array().into_iter().flatten() {
                    open.push(c["id"].clone());
                }
            }
        }
        assert!(open.is_empty());
    }

    #[test]
    fn transcript_only_grows_between_steps() {
        let mut chat = ChatThread::blank();
        chat.push(user("Сделай"));
        let mut before = show(&chat, chat.window);
        for i in 0..8 {
            step(&mut chat, i, false, "результат");
            let now = show(&chat, chat.window);
            assert_eq!(now[..before.len()], before[..], "шаг {i}");
            before = now;
        }
    }

    #[test]
    fn only_a_few_recent_screens_are_sent() {
        let mut chat = ChatThread::blank();
        chat.push(user("Смотри"));
        let mut rewrites = 0;
        let mut before = show(&chat, chat.window);
        for i in 0..9 {
            step(&mut chat, i, true, "окно");
            let now = show(&chat, chat.window);
            let images = now.iter().filter(|m| m["content"].is_array()).count();
            assert!((1..=FRESH).contains(&images));
            rewrites += usize::from(now[..before.len()] != before[..]);
            before = now;
        }
        assert_eq!(rewrites, 2);
    }

    #[test]
    fn long_history_shrinks_with_a_margin_and_keeps_the_task() {
        let mut chat = ChatThread::blank();
        for i in 0..10 {
            chat.push(user(&format!("Вопрос {i}")));
            chat.push(answer(&"текст ".repeat(100)));
        }
        chat.push(user("Главная задача"));
        for i in 0..12 {
            step(&mut chat, i, false, &"вывод ".repeat(200));
        }
        let mut w = Window::default();
        w.fit(&chat, 1_000_000);
        assert_eq!(w, Window::default());
        w.fit(&chat, 6_000);
        let text = serde_json::to_string(&show(&chat, w)).unwrap();
        assert!(w.size(&chat) <= 6_000 && text.contains("Главная задача"));
        assert!(text.contains("Вопрос 3") && text.matches("Твой ответ").count() == 2);
        assert_paired(&show(&chat, w));
        // Следующий шаг помещается без нового сжатия.
        let same = w;
        step(&mut chat, 99, false, "коротко");
        w.fit(&chat, 6_000);
        assert_eq!(w, same);
        // Совсем мало места: шаги превращаются в список, последние два целы.
        w.fit(&chat, 1_500);
        let small = show(&chat, w);
        let text = serde_json::to_string(&small).unwrap();
        assert!(text.contains("Шаг 1 — готово") && text.contains("коротко"));
        assert_paired(&small);
    }

    #[test]
    fn a_correction_belongs_to_the_task() {
        let mut chat = ChatThread::blank();
        chat.push(user("Прошлое"));
        chat.push(answer("Ответ"));
        chat.push(user("Главная задача"));
        for i in 0..6 {
            step(&mut chat, i, false, &"вывод ".repeat(200));
        }
        let mut before = show(&chat, chat.window);
        chat.push(user("в синем цвете"));
        chat.messages.last_mut().unwrap().added = true;
        // Прочитанное не меняется, поэтому перечитывать его не нужно.
        let now = show(&chat, chat.window);
        assert_eq!(now[..before.len()], before[..]);
        before = now;
        step(&mut chat, 6, false, "коротко");
        assert_eq!(show(&chat, chat.window)[..before.len()], before[..]);
        step(&mut chat, 7, false, "коротко");
        // Когда места нет, остаются и задача, и правка, и список сделанного.
        let mut w = chat.window;
        w.fit(&chat, 1_700);
        let small = show(&chat, w);
        let text = serde_json::to_string(&small).unwrap();
        for part in ["Главная задача", "в синем цвете", "Шаг 1 — готово"] {
            assert!(text.contains(part), "{part}: {text}");
        }
        assert_paired(&small);
    }

    #[test]
    fn the_work_done_before_is_not_forgotten() {
        let mut chat = ChatThread::blank();
        chat.push(user("Привет"));
        chat.push(answer("Здравствуй"));
        chat.push(user("Собери корзину"));
        for i in 0..11 {
            step(&mut chat, i, false, &format!("Готово, код 0\nнашёл товар {i} {}", "и ещё ".repeat(150)));
        }
        let mut stopped = answer("");
        stopped.notice = Some("Остановлено".into());
        chat.push(stopped);
        chat.push(user("Покажи, что собрал"));
        let mut w = Window::default();
        w.fit(&chat, 3_000);
        let text = serde_json::to_string(&show(&chat, w)).unwrap();
        assert!(w.start > 3, "{w:?}");
        for part in ["- Привет", "- Собери корзину", "нашёл товар 10", "ещё действий до этого: 3", "Остановлено", "Покажи, что собрал"] {
            assert!(text.contains(part), "{part}: {text}");
        }
        assert!(!text.contains("нашёл товар 2 ") && w.size(&chat) < 3_000);
        assert_eq!(goal(&chat.messages), "«Покажи, что собрал»");
        assert_eq!(goal(&[]), "«»");
    }

    #[test]
    fn interrupted_work_stays_valid() {
        let mut chat = ChatThread::blank();
        chat.push(user("a"));
        chat.push(user("b"));
        step(&mut chat, 1, false, "x");
        chat.messages.pop();
        chat.messages.last_mut().unwrap().calls[0].arguments = "{\"path\":".into();
        chat.push(user("c"));
        chat.push(answer("  "));
        chat.push(ChatMessage::new(Role::System, "старая служебная запись"));
        let out = show(&chat, Window::default());
        assert_paired(&out);
        let roles: Vec<_> = out.iter().map(|m| m["role"].as_str().unwrap()).collect();
        assert_eq!(roles, ["user", "assistant", "tool", "user"]);
        assert_eq!(out[1]["tool_calls"][0]["function"]["arguments"], "{}");
        assert_eq!(out[0]["content"][1]["text"], "b");
    }

    #[test]
    fn date_is_told_once_a_day() {
        let mut chat = ChatThread::blank();
        for text in ["a", "b", "c"] {
            chat.push(user(text));
            chat.push(answer("ответ"));
        }
        let at = |s: &str| s.parse::<chrono::DateTime<chrono::Utc>>().unwrap();
        chat.messages[0].created_at = at("2026-12-22T12:00:00Z");
        chat.messages[2].created_at = at("2026-12-22T12:05:00Z");
        chat.messages[4].created_at = at("2026-12-23T12:00:00Z");
        let out = show(&chat, chat.window);
        assert_eq!(out[0]["content"], "[Сегодня 22.12.2026, вторник]\n\na");
        assert_eq!(out[2]["content"], "b");
        assert_eq!(out[4]["content"], "[Сегодня 23.12.2026, среда]\n\nc");
    }

    #[test]
    fn attached_picture_is_announced_only_when_visible() {
        let mut chat = ChatThread::blank();
        let mut message = user("Что тут?");
        message.images.push("photo".into());
        chat.push(message);
        let seen = show(&chat, chat.window);
        let text = seen[0]["content"][0]["text"].as_str().unwrap();
        assert!(text.starts_with(SEEN) && text.ends_with("Что тут?"));
        assert_eq!(seen[0]["content"][1]["image_url"]["url"], "photo");
        let blind = chat.window.render(&chat, usize::MAX, &mut |_| None);
        assert!(!blind[0]["content"].as_str().unwrap().contains(SEEN));
    }

    #[test]
    fn thinking_is_kept_only_for_the_current_task() {
        let mut chat = ChatThread::blank();
        chat.push(user("a"));
        let mut old = answer("ответ");
        old.thinking = "мысли".into();
        chat.push(old.clone());
        assert_eq!(show(&chat, chat.window)[1]["reasoning_content"], "мысли");
        chat.push(user("b"));
        assert!(show(&chat, chat.window)[1].get("reasoning_content").is_none());
    }
}
