use super::Desk;
use crate::{
    agent::{State, context, recap},
    diff::Diff,
    host::Status,
    storage::{ChatMessage, ChatThread, Role, ToolCall},
};
use std::ops::Range;

const ASIDE: usize = 500;

pub struct Work {
    pub steps: Range<usize>,
    pub title: String,
}

pub fn works(messages: &[ChatMessage], live: bool) -> Vec<Work> {
    let asks = |i: usize| messages[i].role == Role::User;
    let halfway = |i: usize| messages.get(i + 1).is_some_and(|m| m.role != Role::User) && recap::replies(messages, i);
    let starts = |i: &usize| *i == 0 || asks(*i) || halfway(*i);
    let mut bounds: Vec<_> = (0..messages.len()).filter(starts).collect();
    let task = messages.iter().rposition(|m| m.role == Role::User && !m.added).unwrap_or(0);
    let end = if live { task } else { messages.len() };
    bounds.push(messages.len());
    let mut out = Vec::new();
    for pair in bounds.windows(2).filter(|pair| pair[0] < end) {
        let from = pair[0] + usize::from(asks(pair[0]) || halfway(pair[0]));
        let turn = &messages[from..pair[1]];
        let answer = turn.last().filter(|m| m.role == Role::Assistant && m.calls.is_empty());
        if answer.is_none() && pair[1] == messages.len() {
            continue;
        }
        let steps = from..pair[1] - usize::from(answer.is_some());
        let count = messages[steps.clone()].iter().filter(|m| m.role == Role::Tool).count();
        if count == 0 {
            continue;
        }
        let title = match answer.map_or(0., |m| m.took) {
            took if took > 0. => format!("Работал {}", duration(took)),
            _ => format!("Шагов: {count}"),
        };
        out.push(Work { steps, title });
    }
    out
}

pub fn acting(message: &ChatMessage, live: bool, state: &State) -> bool {
    !message.calls.is_empty() || live && matches!(state, State::Thinking { tool: Some(_), .. })
}

pub fn remark(messages: &[ChatMessage], index: usize, acting: bool) -> bool {
    acting && messages[index].content.chars().count() < ASIDE && !recap::replies(messages, index)
}

pub fn thoughts(message: &ChatMessage, busy: bool) -> String {
    let name = if busy { "Рассуждает" } else { "Рассуждения" };
    match message.thought {
        seconds if seconds > 0. => format!("{name} · {}", duration(seconds)),
        _ => name.to_owned(),
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Goal {
    pub text: String,
    pub points: Vec<(String, bool)>,
    pub left: String,
    pub steps: usize,
    pub seconds: f32,
    pub paused: bool,
}

impl Goal {
    pub fn progress(&self) -> String {
        let done = self.points.iter().filter(|(_, done)| *done).count();
        let plan = (!self.points.is_empty()).then(|| format!("{done} из {}", self.points.len()));
        let steps = (self.steps > 0).then(|| format!("Шагов: {}", self.steps));
        let time = (self.seconds > 0.).then(|| duration(self.seconds));
        plan.into_iter().chain(steps).chain(time).collect::<Vec<_>>().join(" · ")
    }

    pub fn rest(&self) -> Option<String> {
        let left = Some(&self.left).filter(|left| !left.is_empty());
        match (left, self.paused) {
            (Some(left), true) => Some(format!("Осталось: {left}")),
            (Some(left), false) => Some(format!("Доделываю: {left}")),
            (None, true) => Some("Не закончено".into()),
            (None, false) => None,
        }
    }
}

pub fn goal(desk: &Desk, chat: &ChatThread) -> Option<Goal> {
    let paused = desk.interrupted(&chat.id);
    let unread = chat.messages.iter().rev().take(2).any(|message| message.amid);
    let shown = (paused || desk.working_on(&chat.id)) && !unread;
    if !shown || !recap::sought(&chat.goal, &chat.messages) {
        return None;
    }
    let plan = recap::plan(&chat.messages).unwrap_or_default();
    let done = plan.done.into_iter().map(|point| (point, true));
    Some(Goal {
        text: context::asks(&chat.messages, 300),
        points: done.chain(plan.left.into_iter().map(|point| (point, false))).collect(),
        left: chat.goal.left.clone(),
        steps: recap::acts(&chat.messages),
        seconds: if paused { chat.goal.spent } else { desk.agent.worked() },
        paused,
    })
}

pub fn resumable(desk: &Desk, chat: &ChatThread) -> bool {
    desk.interrupted(&chat.id) && recap::acts(&chat.messages) > 0 && goal(desk, chat).is_none()
}

pub fn activity(desk: &Desk) -> Option<String> {
    let agent = &desk.agent;
    let chat = desk.chat(&agent.chat_id)?;
    let started = chat.messages.last().is_some_and(|m| {
        m.role == Role::Assistant && !(m.content.is_empty() && m.thinking.is_empty())
    });
    let percent = |part: f32| format!("{:.0}%", part * 100.);
    Some(match &agent.state {
        State::Idle | State::Asking(_) => return None,
        State::Waiting => match &agent.host.status {
            Status::Loading(label, Some(part)) => format!("{label} · {}", percent(*part)),
            Status::Loading(label, None) => label.clone(),
            _ => "Запускаю модель".into(),
        },
        State::Thinking { .. } if agent.musing().is_some() => agent.musing()?.into(),
        State::Thinking { tool: Some(_), .. } => "Готовлю действие".into(),
        State::Thinking { reading: Some(part), .. } if *part < 0.98 => {
            format!("Читаю · {}", percent(*part))
        }
        State::Thinking { .. } if started => return None,
        State::Thinking { .. } => "Думаю".into(),
        State::Working(title) => title.clone(),
    })
}

pub fn call_of(messages: &[ChatMessage], index: usize) -> Option<&ToolCall> {
    let id = &messages[index].tool.as_ref()?.call_id;
    messages[..index].iter().rev().take(20).flat_map(|m| &m.calls).find(|c| c.id == *id)
}

pub fn change_of(call: &ToolCall) -> Option<Diff> {
    let arguments: serde_json::Value = serde_json::from_str(&call.arguments).ok()?;
    let text = |key: &str| arguments[key].as_str().unwrap_or_default();
    Some(match call.name.as_str() {
        "edit_file" => Diff::new(text("old_text"), text("new_text")),
        "write_file" => Diff::new("", text("content")),
        _ => return None,
    })
}

pub fn pretty(arguments: &str) -> String {
    let Ok(serde_json::Value::Object(fields)) = serde_json::from_str(arguments) else {
        return arguments.to_owned();
    };
    fields
        .iter()
        .map(|(key, value)| match value.as_str() {
            Some(text) if text.contains('\n') => format!("{key}:\n{text}"),
            Some(text) => format!("{key}: {text}"),
            None => format!("{key}: {value}"),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn duration(seconds: f32) -> String {
    match seconds.round().max(1.) as u32 {
        s @ 0..60 => format!("{s} с"),
        s @ 60..3600 => format!("{} мин {} с", s / 60, s % 60),
        s => format!("{} ч {} мин", s / 3600, s / 60 % 60),
    }
}

pub fn pace(took: f32, speed: f32) -> String {
    let took = Some(took).filter(|t| *t > 0.).map(duration);
    let speed = Some(speed).filter(|s| *s > 0.).map(|s| format!("{s:.0} ток/с"));
    took.into_iter().chain(speed).collect::<Vec<_>>().join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_is_readable() {
        assert_eq!(duration(0.2), "1 с");
        assert_eq!(duration(59.4), "59 с");
        assert_eq!(duration(72.), "1 мин 12 с");
        assert_eq!(duration(7_390.), "2 ч 3 мин");
        assert_eq!(pace(8.2, 41.6), "8 с · 42 ток/с");
        assert_eq!(pace(8., 0.), "8 с");
        assert_eq!(pace(0., 41.6), "42 ток/с");
    }

    fn talk(roles: &str) -> Vec<ChatMessage> {
        roles
            .chars()
            .map(|role| {
                let mut message = ChatMessage::new(
                    match role {
                        'u' | 'a' => Role::User,
                        't' => Role::Tool,
                        _ => Role::Assistant,
                    },
                    "",
                );
                message.added = role == 'a';
                match role {
                    'c' => message.calls.push(ToolCall::default()),
                    'd' => message.took = 72.,
                    's' => message.content = "Качаю карту".into(),
                    'r' => {
                        message.content = "Качаю карту".into();
                        message.calls.push(ToolCall::default());
                    }
                    _ => (),
                }
                message
            })
            .collect()
    }

    fn outline(roles: &str, live: bool) -> Vec<(Range<usize>, String)> {
        works(&talk(roles), live).into_iter().map(|work| (work.steps, work.title)).collect()
    }

    #[test]
    fn finished_steps_are_folded() {
        assert_eq!(outline("uctctd", false), [(1..5, "Работал 1 мин 12 с".to_owned())]);
        assert!(outline("ud", false).is_empty());
        assert!(outline("uct", false).is_empty());
        assert_eq!(outline("ucte", false), [(1..3, "Шагов: 1".to_owned())]);
        assert_eq!(outline("uctduct", true), [(1..3, "Работал 1 мин 12 с".to_owned())]);
        assert!(outline("uctact", true).is_empty());
        let added = [(1..3, "Шагов: 1".to_owned()), (4..6, "Работал 1 мин 12 с".to_owned())];
        assert_eq!(outline("uctactd", false), added);
        assert!(outline("", false).is_empty());
    }

    #[test]
    fn an_answer_in_the_middle_of_work_stays_in_sight() {
        let parts = [(1..3, "Шагов: 1".to_owned()), (5..8, "Работал 1 мин 12 с".to_owned())];
        assert_eq!(outline("uctartctd", false), parts);
        assert_eq!(outline("uctasctd", false), [(1..3, "Шагов: 1".to_owned()), (5..7, "Работал 1 мин 12 с".to_owned())]);
        let talk = talk("uratrtr");
        let hidden: Vec<_> = (0..talk.len()).map(|i| remark(&talk, i, true)).collect();
        assert!(hidden[1] && !hidden[4] && hidden[6], "{hidden:?}");
    }
}
