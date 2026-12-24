use super::{context::task, kinds};
use crate::storage::{Aside, ChatMessage, Goal, Outcome, Role, Will, Window};
use anyhow::{Context, Result, ensure};
use serde_json::Value;

const FAILURES: usize = 8;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub done: Vec<String>,
    pub left: Vec<String>,
}

impl Plan {
    pub fn read(arguments: &str) -> Result<Self> {
        let fields: Value = serde_json::from_str(arguments).context("Ошибка в аргументах")?;
        let list = |key: &str| -> Vec<String> {
            let items = match &fields[key] {
                Value::Array(items) => items.clone(),
                Value::String(text) => match serde_json::from_str(text) {
                    Ok(Value::Array(items)) => items,
                    _ => text.lines().map(Value::from).collect(),
                },
                _ => Vec::new(),
            };
            let text = |item: &Value| item.as_str().map_or_else(|| item.to_string(), str::to_owned);
            items.iter().map(|item| line(&text(item), 160)).filter(|item| !item.is_empty()).collect()
        };
        let plan = Self { done: list("done"), left: list("left") };
        ensure!(plan.count() > 0, "План пустой. Напиши в left, что нужно сделать");
        Ok(plan)
    }

    pub fn count(&self) -> usize {
        self.done.len() + self.left.len()
    }

    pub fn title(&self) -> String {
        format!("План: сделано {} из {}", self.done.len(), self.count())
    }

    pub fn told(&self) -> String {
        let list = |items: &[String], longest| crate::text::clip(&items.join("; "), longest);
        let mut text = String::new();
        if !self.done.is_empty() {
            text.push_str(&format!(" По плану сделано: {}.", list(&self.done, 600)));
        }
        if !self.left.is_empty() {
            text.push_str(&format!(" По плану осталось: {}.", list(&self.left, 900)));
        }
        text
    }
}

pub fn line(text: &str, longest: usize) -> String {
    crate::text::clip(&text.split_whitespace().collect::<Vec<_>>().join(" "), longest)
}

pub fn replies(messages: &[ChatMessage], index: usize) -> bool {
    let says = |m: &ChatMessage| m.role == Role::Assistant && !m.content.trim().is_empty();
    let before = messages[..index].iter().rev().find(|m| m.role == Role::User || says(m));
    says(&messages[index]) && before.is_some_and(|m| m.role == Role::User && m.added)
}

fn work(messages: &[ChatMessage]) -> &[ChatMessage] {
    &messages[task(messages).min(messages.len())..]
}

fn last_plan(messages: &[ChatMessage]) -> Option<Plan> {
    let written = |id: &str| {
        let results = messages.iter().filter_map(|m| m.tool.as_ref());
        results.filter(|tool| tool.call_id == id).any(|tool| tool.outcome == Outcome::Ok)
    };
    let calls = messages.iter().rev().flat_map(|m| m.calls.iter().rev());
    let mut plans = calls.filter(|call| call.name == kinds::PLAN && written(&call.id));
    plans.find_map(|call| Plan::read(&call.arguments).ok())
}

pub fn plan(messages: &[ChatMessage]) -> Option<Plan> {
    last_plan(work(messages))
}

pub fn sought(goal: &Goal, messages: &[ChatMessage]) -> bool {
    match goal.will {
        Will::Full => true,
        Will::Off => false,
        Will::Auto => !goal.left.is_empty() || plan(messages).is_some(),
    }
}

pub fn acts(messages: &[ChatMessage]) -> usize {
    let work = work(messages);
    let plans = work.iter().flat_map(|m| &m.calls).filter(|call| call.name == kinds::PLAN).count();
    work.iter().filter(|m| m.role == Role::Tool).count().saturating_sub(plans)
}

pub fn steps<'a>(
    messages: impl Iterator<Item = &'a ChatMessage>,
    keep: usize,
    longest: usize,
) -> Vec<String> {
    let mut lines: Vec<_> = messages
        .filter(|m| m.aside.is_none())
        .filter_map(|m| m.tool.as_ref().map(|t| (m, t)))
        .map(|(m, t)| {
            let mark = match t.outcome {
                Outcome::Ok if m.vain => "ничего не изменилось",
                Outcome::Ok => "готово",
                Outcome::Failed => "ошибка",
                Outcome::Denied => "отклонено",
            };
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

pub fn failures(messages: &[ChatMessage], keep: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for message in messages {
        let Some(result) = &message.tool else { continue };
        let fine = result.outcome == Outcome::Ok;
        let worked = fine && !message.vain && message.aside.is_none();
        if worked || message.content.starts_with("Не выполнялось") {
            continue;
        }
        let said = message.content.split("\n[").next().unwrap_or_default();
        let why = match fine {
            true if message.vain => line(said.lines().next().unwrap_or_default(), 160),
            true => "ничего нового не дало".into(),
            false => line(said, 160),
        };
        let line = format!("- {} — {why}", line(&result.title, 120));
        lines.retain(|known| *known != line);
        lines.push(line);
    }
    lines.drain(..lines.len().saturating_sub(keep));
    lines
}

pub fn recap(messages: &[ChatMessage], window: &Window, room: usize) -> String {
    let current = task(messages);
    let hidden = &messages[current..window.steps.clamp(current, messages.len())];
    let mut text = String::new();
    let mut add = |title: &str, lines: String| {
        if !lines.is_empty() {
            text.push_str(&format!("\n\n[{title}:\n{lines}]"));
        }
    };
    let plans = |m: &&ChatMessage| m.tool.as_ref().is_some_and(|t| t.title.starts_with("План: "));
    let fine = |m: &&ChatMessage| m.tool.as_ref().is_some_and(|t| t.outcome == Outcome::Ok);
    let done = hidden.iter().filter(fine).filter(|m| !plans(m) && !m.vain);
    add("По этой задаче уже сделано", steps(done, (room / 150).clamp(12, 24), 100).join("\n"));
    add("Пробовал, не вышло", failures(hidden, FAILURES).join("\n"));
    let notes = messages.get(window.notes).filter(|_| window.notes > current);
    let notes = notes.filter(|m| m.aside == Some(Aside::Notes));
    add("Важное, что ты уже узнал", notes.map(|m| m.thinking.clone()).unwrap_or_default());
    if let Some(plan) = last_plan(hidden) {
        text.push_str(&format!("\n\n[{}]", plan.told().trim_start()));
    }
    crate::text::clip_middle(&text, room)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{ToolCall, ToolResult};
    use serde_json::json;

    fn act(title: &str, outcome: Outcome, text: &str) -> ChatMessage {
        let mut message = ChatMessage::new(Role::Tool, text);
        let call_id = title.to_owned();
        message.tool = Some(ToolResult { call_id, title: title.into(), outcome, observation: false });
        message
    }

    #[test]
    fn a_plan_comes_in_any_shape() {
        let read = |v: Value| Plan::read(&v.to_string()).unwrap();
        let plan = read(json!({"done":["а"],"left":["б", " ", "в"]}));
        assert_eq!((plan.title().as_str(), plan.left.len()), ("План: сделано 1 из 3", 2));
        assert_eq!(read(json!({"left":"б\nв"})).left, ["б", "в"]);
        assert_eq!(read(json!({"left":"[\"б\"]"})).left, ["б"]);
        assert!(Plan::read("{}").is_err() && Plan::read("{\"left\":").is_err());
    }

    #[test]
    fn failures_are_told_once_and_with_a_reason() {
        let mut empty = act("Смотрю папку a", Outcome::Ok, "a\nb");
        empty.aside = Some(Aside::Failed);
        let mut vain = act("Клик", Outcome::Ok, "В окне ничего не изменилось.\nwindow_id=1");
        vain.vain = true;
        let messages = [
            act("Читаю a.txt", Outcome::Ok, "текст"),
            act("Читаю b.txt", Outcome::Failed, "Файла нет\n[Эта ошибка повторяется]"),
            act("Читаю b.txt", Outcome::Failed, "Файла нет"),
            act("Клик", Outcome::Denied, "Не выполнялось: предыдущий шаг не удался."),
            empty,
            vain,
        ];
        assert_eq!(
            failures(&messages, 8),
            [
                "- Читаю b.txt — Файла нет",
                "- Смотрю папку a — ничего нового не дало",
                "- Клик — В окне ничего не изменилось."
            ]
        );
        assert_eq!(failures(&messages, 1).len(), 1);
    }

    #[test]
    fn the_last_plan_of_this_task_counts() {
        let plan_call = |left: &str| {
            let mut message = ChatMessage::new(Role::Assistant, "");
            let arguments = json!({"left":[left]}).to_string();
            message.calls.push(ToolCall { id: left.into(), name: kinds::PLAN.into(), arguments });
            message
        };
        let user = || ChatMessage::new(Role::User, "Сделай");
        let mut messages = vec![user(), plan_call("старое"), user()];
        assert_eq!(plan(&messages), None);
        let written = |id: &str, outcome: Outcome| {
            let mut message = act("План: сделано 0 из 1", outcome, "");
            message.tool.as_mut().unwrap().call_id = id.into();
            message
        };
        messages.extend([plan_call("первое"), written("первое", Outcome::Ok)]);
        messages.extend([plan_call("второе"), written("второе", Outcome::Ok)]);
        messages.push(act("Читаю", Outcome::Ok, ""));
        assert_eq!(plan(&messages).unwrap().left, ["второе"]);
        assert_eq!(acts(&messages), 1);
        messages.extend([plan_call("третье"), written("третье", Outcome::Denied), plan_call("четвёртое")]);
        assert_eq!(plan(&messages).unwrap().left, ["второе"], "план записан, только если вызов выполнен");
    }

    #[test]
    fn a_goal_is_a_plan_or_work_left_or_the_users_wish() {
        let mut messages = vec![ChatMessage::new(Role::User, "Какая погода?")];
        messages.extend((0..9).map(|_| act("Ищу", Outcome::Ok, "")));
        let goal = |will: Will, left: &str| Goal { will, left: left.into(), ..Goal::default() };
        assert!(!sought(&goal(Will::Auto, ""), &messages), "обычные действия целью не становятся");
        assert!(sought(&goal(Will::Auto, "проверить 8 файлов"), &messages));
        assert!(sought(&goal(Will::Full, ""), &messages[..1]));
        assert!(!sought(&goal(Will::Off, "проверить 8 файлов"), &messages));
    }
}
