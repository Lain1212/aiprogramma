use super::{App, diff::Diff, theme, thread::Act};
use crate::{
    agent::{Decision, Helper, Question, Stage, tools},
    storage::{ChatMessage, Outcome, Role, ToolCall},
};
use egui::{CornerRadius, Frame, Margin, RichText, Stroke, Ui, vec2};
use egui_phosphor::regular as icon;
use std::{ops::Range, rc::Rc};

struct Work {
    steps: Range<usize>,
    title: String,
}

fn works(messages: &[ChatMessage], live: bool) -> Vec<Work> {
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

impl App {
    pub(super) fn conversation(&mut self, ui: &mut Ui, act: &mut Option<Act>) {
        let count = self.current.messages.len();
        let mut works = works(&self.current.messages, self.working_here()).into_iter().peekable();
        let mut index = 0;
        while index < count {
            let Some(work) = works.next_if(|work| work.steps.start == index) else {
                self.sized(ui, index, count, act);
                index += 1;
                continue;
            };
            index = work.steps.end;
            ui.push_id(("work", work.steps.start), |ui| {
                ui.add_space(6.);
                let header = |ui: &mut Ui| theme::caption(ui, theme::weak(work.title).size(14.));
                theme::unfold(ui, "work", false, header, |ui| {
                    for index in work.steps {
                        self.sized(ui, index, count, act);
                    }
                });
                ui.add_space(2.);
                ui.separator();
                ui.add_space(2.);
            });
        }
    }

    pub(super) fn worked(&self, answer: usize) -> bool {
        answer > 0 && self.current.messages[answer - 1].role == Role::Tool
    }

    fn call_of(&self, index: usize) -> Option<&ToolCall> {
        let id = &self.current.messages[index].tool.as_ref()?.call_id;
        self.current.messages[..index]
            .iter()
            .rev()
            .take(20)
            .flat_map(|m| &m.calls)
            .find(|c| c.id == *id)
    }

    fn change_of(&mut self, index: usize) -> Option<Rc<Diff>> {
        let call = self.call_of(index).filter(|c| ["edit_file", "write_file"].contains(&c.name.as_str()))?;
        let id = call.id.clone();
        if let Some(diff) = self.diffs.get(&id) {
            return Some(diff.clone());
        }
        let arguments: serde_json::Value = serde_json::from_str(&call.arguments).ok()?;
        let text = |key: &str| arguments[key].as_str().unwrap_or_default();
        let diff = Rc::new(match call.name.as_str() {
            "edit_file" => Diff::new(text("old_text"), text("new_text")),
            _ => Diff::new("", text("content")),
        });
        self.diffs.insert(id, diff.clone());
        Some(diff)
    }

    pub(super) fn tool(&mut self, ui: &mut Ui, index: usize) {
        let diff = self.change_of(index);
        let message = &self.current.messages[index];
        let Some(result) = &message.tool else { return };
        let call = self.call_of(index);
        let name = call.map_or("", |c| c.name.as_str());
        let fine = result.outcome == Outcome::Ok;
        let (mark, color) = match result.outcome {
            Outcome::Ok => (mark(name), theme::c().weak),
            Outcome::Failed => (icon::WARNING, theme::c().warn),
            Outcome::Denied => (icon::PROHIBIT, theme::c().weak),
        };
        let readable = fine && ["web_search", "open_page", tools::HELPERS, tools::SKILL].contains(&name);
        let arguments = call.map(|c| pretty(&c.arguments)).unwrap_or_default();
        let images = message.images.clone();
        let content = message.content.clone();
        let title = result.title.clone();
        let header = |ui: &mut Ui| {
            theme::caption(ui, RichText::new(mark).color(color).size(15.));
            theme::caption(ui, theme::weak(title).size(14.));
            if let Some(diff) = diff.as_ref().filter(|_| fine) {
                diff.counts(ui);
            }
        };
        theme::unfold(ui, "step", false, header, |ui| {
            framed(ui, |ui| {
                if readable {
                    theme::scroll("page", 360.).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        super::markdown::show_quiet(ui, &content);
                    });
                    return;
                }
                match &diff {
                    Some(diff) => diff.show(ui),
                    None if arguments.is_empty() => (),
                    None => code(ui, "Запрос", &arguments),
                }
                for name in &images {
                    self.picture(ui, name, vec2(560., 360.));
                }
                if diff.is_none() || !fine {
                    code(ui, "Результат", content.trim());
                }
            });
        });
    }
}

fn mark(tool: &str) -> &'static str {
    match tool {
        "run_command" => icon::TERMINAL_WINDOW,
        "read_file" => icon::FILE_TEXT,
        "write_file" => icon::FILE_PLUS,
        "edit_file" => icon::PENCIL_SIMPLE_LINE,
        "list_files" => icon::MAGNIFYING_GLASS,
        "move_path" => icon::FOLDER_OPEN,
        "delete_path" => icon::TRASH,
        "remember" => icon::BOOKMARK_SIMPLE,
        "web_search" | "open_page" | "open_site" | "browser" => icon::GLOBE,
        "play_video" => icon::PLAY_CIRCLE,
        "look" | "list_windows" => icon::EYE,
        "click" | "drag" | "scroll" => icon::CURSOR_CLICK,
        "type_text" | "press_key" => icon::KEYBOARD,
        "open_app" | "window" | "focus_window" => icon::APP_WINDOW,
        tools::HELPERS => icon::USERS_THREE,
        tools::SKILL => icon::PUZZLE_PIECE,
        _ => icon::CHECK,
    }
}

fn framed(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    Frame::new()
        .stroke(Stroke::new(1_f32, theme::c().line))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui);
        });
}

fn pretty(arguments: &str) -> String {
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

pub(super) fn duration(seconds: f32) -> String {
    match seconds.round().max(1.) as u32 {
        s @ 0..60 => format!("{s} с"),
        s => format!("{} мин {} с", s / 60, s % 60),
    }
}

pub(super) fn pace(took: f32, speed: f32) -> String {
    let took = Some(took).filter(|t| *t > 0.).map(duration);
    let speed = Some(speed).filter(|s| *s > 0.).map(|s| format!("{s:.0} ток/с"));
    took.into_iter().chain(speed).collect::<Vec<_>>().join(" · ")
}

pub(super) fn helpers(ui: &mut Ui, helpers: &[Helper]) {
    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 6.;
        for helper in helpers {
            ui.horizontal(|ui| {
                let (mark, color) = match helper.stage {
                    Stage::Done => (icon::CHECK, theme::c().good),
                    Stage::Failed => (icon::WARNING, theme::c().warn),
                    Stage::Working => (icon::ROBOT, theme::c().text),
                    Stage::Waiting => (icon::HOURGLASS, theme::c().weak),
                };
                theme::caption(ui, RichText::new(mark).color(color).size(15.));
                let bright = helper.stage == Stage::Working;
                let color = if bright { theme::c().text } else { theme::c().weak };
                let task = helper.task.split_whitespace().collect::<Vec<_>>().join(" ");
                theme::caption(ui, RichText::new(task).color(color).size(14.));
            });
            if helper.stage == Stage::Working {
                ui.horizontal(|ui| {
                    ui.add_space(23.);
                    theme::busy(ui);
                    theme::caption(ui, theme::weak(&helper.note).size(13.));
                });
            }
        }
    });
}

fn code(ui: &mut Ui, title: &str, text: &str) {
    ui.label(theme::weak(title).size(12.));
    theme::scroll(title, 260.).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(text).monospace().size(12.5));
    });
}

pub(super) fn ask(ui: &mut Ui, question: &Question, act: &mut Option<Act>) {
    ui.add_space(8.);
    let border = if question.danger.is_some() { theme::c().bad } else { theme::c().line };
    theme::card().stroke(Stroke::new(1_f32, border)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(theme::title("Разрешить действие?", 16.));
        if let Some(why) = question.danger {
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::WARNING).color(theme::c().bad));
                ui.label(RichText::new(why).color(theme::c().bad));
            });
        }
        if let Some((about, old, new)) = question.change() {
            ui.label(theme::weak(about));
            framed(ui, |ui| Diff::new(old, new).show(ui));
        } else if !question.detail.contains(&question.title) {
            ui.label(&question.title);
        }
        if question.detail != question.title && question.change().is_none() {
            Frame::new()
                .fill(theme::c().side)
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    theme::scroll("detail", 220.).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(&question.detail).monospace().size(12.5));
                    });
                });
        }
        ui.add_space(4.);
        ui.horizontal_wrapped(|ui| {
            if theme::primary(ui, "Разрешить").clicked() {
                *act = Some(Act::Decide(Decision::Once));
            }
            if question.danger.is_none() {
                let more = if question.window { question.place() } else { "До конца задачи" };
                if theme::second(ui, more).clicked() {
                    *act = Some(Act::Decide(Decision::More));
                }
            }
            if theme::second(ui, "Отклонить").clicked() {
                *act = Some(Act::Decide(Decision::Deny));
            }
        });
        ui.label(theme::weak("Или напишите ниже, как сделать иначе").size(12.5));
    });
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
