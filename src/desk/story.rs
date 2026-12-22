//! Как рассказать о работе помощника. Окно и телефон показывают одно и то же.
use crate::storage::{ChatMessage, Role, ToolCall};
use std::ops::Range;

/// Шаги законченной задачи, свёрнутые в одну строку.
pub struct Work {
    pub steps: Range<usize>,
    pub title: String,
}

pub fn works(messages: &[ChatMessage], live: bool) -> Vec<Work> {
    let starts = |i: &usize| *i == 0 || messages[*i].role == Role::User;
    let mut bounds: Vec<_> = (0..messages.len()).filter(starts).collect();
    let task = messages.iter().rposition(|m| m.role == Role::User && !m.added).unwrap_or(0);
    let end = if live { task } else { messages.len() };
    bounds.push(messages.len());
    let mut out = Vec::new();
    for pair in bounds.windows(2).filter(|pair| pair[0] < end) {
        let from = pair[0] + usize::from(messages[pair[0]].role == Role::User);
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

/// Вызов, на который отвечает это сообщение.
pub fn call_of(messages: &[ChatMessage], index: usize) -> Option<&ToolCall> {
    let id = &messages[index].tool.as_ref()?.call_id;
    messages[..index].iter().rev().take(20).flat_map(|m| &m.calls).find(|c| c.id == *id)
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
        s => format!("{} мин {} с", s / 60, s % 60),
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
}
