use super::recap::{line, recap, steps};
use crate::storage::{Aside, ChatMessage, ChatThread, Planned, Role, Window};
use chrono::NaiveDate;
use serde_json::{Value, json};
use std::collections::HashSet;

const IMAGE: usize = 3_000;
const BRIEF: usize = 300;
const FRESH: usize = 3;
const PICTURES: usize = 4;
const SEEN: &str = "[Пользователь приложил картинку, ты её уже видишь. Инструменты для неё не нужны.]";

/// Когда пришло сообщение. Берётся из него самого, поэтому уже прочитанное моделью не меняется.
/// День называется один раз, дальше хватает часов.
fn moment(message: &ChatMessage, told: &mut Option<NaiveDate>) -> String {
    let at = message.created_at.with_timezone(&chrono::Local);
    let (day, time) = (at.date_naive(), at.format("%H:%M"));
    if told.replace(day) == Some(day) {
        return format!("[Время {time}]");
    }
    const NAMES: [&str; 7] =
        ["понедельник", "вторник", "среда", "четверг", "пятница", "суббота", "воскресенье"];
    let name = NAMES[chrono::Datelike::weekday(&day).num_days_from_monday() as usize];
    format!("[Сегодня {}, {name}, {time}]", day.format("%d.%m.%Y"))
}

const ADDED: &str = "[Пользователь дописал это, пока ты работал. Его слова важнее прежнего плана: что стало не нужно, не делай. Остальное продолжай с того места, где остановился, сделанное не повторяй.]";

fn added(undone: &str) -> String {
    if undone.is_empty() {
        return ADDED.into();
    }
    format!(
        "[Пользователь написал это, пока ты работал. Сделанное не повторяй. Ещё не сделано:{undone}\nЭтих результатов пока нет. Реши по словам пользователя, что из списка всё ещё нужно, и вызови только это. Ненужное просто пропусти, удалять нечего.]"
    )
}

const SPOKEN: &str = "[Сказано голосом, ответ прозвучит вслух. Ответь одной-тремя короткими фразами, без списков, таблиц и ссылок, если о них не просили. Слова могли распознаться неточно.]";

const QUICK: &str = "[Спросили из строки поверх другой программы. Отвечай кратко. Если просят перевести, исправить или написать текст, верни только готовый текст, без вступления, кавычек и пояснений: его вставят на место выделенного.]";

fn planned(planned: Planned) -> &'static str {
    match planned {
        Planned::Task => {
            "[Пришло время по расписанию. Пользователь попросил об этом раньше и сейчас может не смотреть на экран. Сделай сразу, заново в расписание не записывай.]"
        }
        Planned::Check => {
            "[Проверка по расписанию. Узнай, случилось ли это. Если да, вызови schedule с do=met и коротко скажи об этом. Если ещё нет, ответь одной короткой фразой: проверка повторится сама, ждать не нужно.]"
        }
        Planned::Note => "",
    }
}

/// Где началась нынешняя задача.
pub fn task(messages: &[ChatMessage]) -> usize {
    messages.iter().rposition(|m| m.role == Role::User && !m.added).unwrap_or(0)
}

fn recent(indexes: Vec<usize>, keep: usize) -> usize {
    let cut = indexes.len().saturating_sub(1) / keep * keep;
    indexes.get(cut).copied().unwrap_or(0)
}

/// О чём попросил пользователь, вместе с тем, что дописал потом.
pub fn asks(messages: &[ChatMessage], longest: usize) -> String {
    let asks: Vec<_> = messages[task(messages).min(messages.len())..]
        .iter()
        .filter(|m| m.role == Role::User && !m.content.trim().is_empty())
        .map(|m| line(&m.content, longest))
        .collect();
    asks.join(" / ")
}

pub fn goal(messages: &[ChatMessage]) -> String {
    format!("«{}»", asks(messages, 300))
}

// llama.cpp не перечитывает неизменное начало запроса, поэтому переписка только дописывается.
impl Window {
    /// Ужимает переписку сразу с запасом, чтобы не перечитывать её на каждом шаге.
    pub fn fit(&mut self, chat: &ChatThread, limit: usize) {
        let all = &chat.messages;
        let count = all.len();
        let marks = [self.start, self.brief, self.steps, self.notes, self.cut];
        if marks.iter().any(|mark| *mark > count) {
            *self = Self::default();
        }
        if self.size(chat, limit) <= limit {
            return;
        }
        let current = task(all);
        let seen = |i: &usize| all[*i].aside.is_none();
        let notes = (current..count).rev().find(|i| all[*i].aside == Some(Aside::Notes));
        self.notes = notes.unwrap_or(0);
        let results: Vec<_> =
            (self.start..count).filter(seen).filter(|i| all[*i].role == Role::Tool).collect();
        self.brief = self.brief.max(results.len().checked_sub(2).map_or(0, |i| results[i]));
        let asks = (self.start + 1..=current).filter(|i| all[*i].role == Role::User).collect();
        self.advance(chat, limit, asks, |window, at| window.start = at);
        let mut steps: Vec<_> = (current + 1..count)
            .filter(seen)
            .filter(|i| all[*i].role == Role::Assistant && !all[*i].calls.is_empty())
            .collect();
        // Два последних шага модель видит целиком.
        steps.truncate(if steps.len() > 2 { steps.len() - 1 } else { 0 });
        let hidden = self.steps.max(current + 1);
        steps.retain(|i| *i > hidden);
        self.advance(chat, limit, steps, |window, at| window.steps = at);
        if self.size(chat, limit) > limit {
            self.cut = count;
        }
    }

    // Переписка бывает на тысячи сообщений, поэтому граница ищется делением пополам.
    fn advance(
        &mut self,
        chat: &ChatThread,
        limit: usize,
        places: Vec<usize>,
        set: impl Fn(&mut Self, usize),
    ) {
        let tight = |window: &Self| window.size(chat, limit) > limit * 3 / 5;
        let Some(last) = places.last().filter(|_| tight(self)) else { return };
        let moved = |at: usize| {
            let mut window = *self;
            set(&mut window, at);
            window
        };
        let enough = places.partition_point(|at| tight(&moved(*at)));
        *self = moved(*places.get(enough).unwrap_or(last));
    }

    pub fn size(&self, chat: &ChatThread, limit: usize) -> usize {
        let load = &mut |_: &str| Some(String::new());
        self.render(chat, longest(limit), load).iter().map(measure).sum()
    }

    pub fn render(
        &self,
        chat: &ChatThread,
        longest: usize,
        load: &mut dyn FnMut(&str) -> Option<String>,
    ) -> Vec<Value> {
        let all = &chat.messages;
        let current = task(all);
        let of = |f: &dyn Fn(&ChatMessage) -> bool| {
            let seen = |i: &usize| all[*i].aside.is_none() && f(&all[*i]);
            (self.start..all.len()).filter(seen).collect::<Vec<_>>()
        };
        let fresh =
            recent(of(&|m| m.tool.as_ref().is_some_and(|t| t.observation)), FRESH);
        let pictured = recent(of(&|m| m.role == Role::User && !m.images.is_empty()), PICTURES);
        let mut out: Vec<Value> = Vec::new();
        let mut open: Vec<String> = Vec::new();
        let close = |out: &mut Vec<Value>, open: &mut Vec<String>| {
            for id in open.drain(..) {
                out.push(json!({"role":"tool","tool_call_id":id,"content":"Не выполнено."}));
            }
        };
        let mut known = HashSet::new();
        let mut day = None;
        for (i, m) in all.iter().enumerate().skip(self.start) {
            let folded = i > current && i < self.steps && m.role != Role::User;
            if folded || m.aside.is_some() {
                continue;
            }
            match m.role {
                Role::User => {
                    close(&mut out, &mut open);
                    let mut text = crate::text::clip_middle(&m.content, longest);
                    if m.spoken {
                        text = format!("{SPOKEN}\n\n{text}");
                    }
                    if m.quick {
                        text = format!("{QUICK}\n\n{text}");
                    }
                    if let Some(kind) = m.planned {
                        text = format!("{}\n\n{text}", planned(kind));
                    }
                    if m.added {
                        text = format!("{}\n\n{text}", added(&m.undone));
                    }
                    if i == self.start && i > 0 {
                        text = format!("{}\n\n{text}", forgotten(&all[..i]));
                    }
                    if i == current && self.steps.max(self.notes) > current {
                        text.push_str(&recap(all, self, (longest / 3 * 2).max(2_000)));
                    }
                    text.push_str(&m.hint);
                    text = format!("{}\n\n{text}", moment(m, &mut day));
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
                    // От слишком длинного ответа остаётся конец: его и продолжают.
                    let said = crate::text::tail(&m.content, longest);
                    let whole = said.len() == m.content.len();
                    let mut v = json!({"role":"assistant","content":said});
                    if i > current && whole && !m.thinking.is_empty() {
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
                    let mut text = if stale {
                        "[старый снимок убран, при необходимости посмотри заново]".to_owned()
                    } else if i < self.brief {
                        crate::text::clip(&m.content, BRIEF)
                    } else if i < self.cut {
                        crate::text::clip_middle(&m.content, (longest / 4).max(BRIEF))
                    } else {
                        m.content.clone()
                    };
                    text.push_str(&m.hint);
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
                _ => (),
            }
        }
        close(&mut out, &mut open);
        out
    }
}

/// Сколько места может занять одно сообщение.
pub fn longest(limit: usize) -> usize {
    limit * 2 / 3
}

// Шаблоны моделей ломаются от неправильного JSON даже в неудачных вызовах.
fn valid(arguments: &str) -> &str {
    if serde_json::from_str::<Value>(arguments).is_ok_and(|v| v.is_object()) {
        arguments
    } else {
        "{}"
    }
}

// Два сообщения пользователя подряд часть моделей не принимает.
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
        for step in steps(part.iter(), 8, 140) {
            text.push_str(&format!("\n    {step}"));
        }
        let answer = part.iter().rev().find(|m| m.role == Role::Assistant && m.aside.is_none());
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
    use crate::storage::{Outcome, ToolCall, ToolResult};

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
        assert!(w.size(&chat, 6_000) <= 6_000 && text.contains("Главная задача"));
        assert!(text.contains("Вопрос 3") && text.matches("Твой ответ").count() == 2);
        assert_paired(&show(&chat, w));
        let same = w;
        step(&mut chat, 99, false, "коротко");
        w.fit(&chat, 6_000);
        assert_eq!(w, same);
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
        let now = show(&chat, chat.window);
        assert_eq!(now[..before.len()], before[..]);
        before = now;
        step(&mut chat, 6, false, "коротко");
        assert_eq!(show(&chat, chat.window)[..before.len()], before[..]);
        step(&mut chat, 7, false, "коротко");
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
        assert!(!text.contains("нашёл товар 2 ") && w.size(&chat, 3_000) < 3_000);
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
        assert!(out[0]["content"][1]["text"].as_str().unwrap().ends_with("]\n\nb"), "{}", out[0]);
    }

    #[test]
    fn the_day_is_told_once_and_the_time_every_time() {
        let mut chat = ChatThread::blank();
        for text in ["a", "b", "c"] {
            chat.push(user(text));
            chat.push(answer("ответ"));
        }
        let at = |s: &str| {
            let naive = chrono::NaiveDateTime::parse_from_str(s, "%d.%m.%Y %H:%M").unwrap();
            naive.and_local_timezone(chrono::Local).unwrap().with_timezone(&chrono::Utc)
        };
        chat.messages[0].created_at = at("22.12.2026 12:00");
        chat.messages[2].created_at = at("22.12.2026 18:05");
        chat.messages[4].created_at = at("23.12.2026 09:30");
        let out = show(&chat, chat.window);
        assert_eq!(out[0]["content"], "[Сегодня 22.12.2026, вторник, 12:00]\n\na");
        assert_eq!(out[2]["content"], "[Время 18:05]\n\nb");
        assert_eq!(out[4]["content"], "[Сегодня 23.12.2026, среда, 09:30]\n\nc");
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
