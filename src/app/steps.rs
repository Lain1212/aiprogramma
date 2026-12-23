use super::{App, diff, theme, thread::Act};
use crate::{
    agent::{
        Decision, Helper, Question, Stage,
        kinds::{self, Mark, Shape},
    },
    desk::{
        offers::Offer,
        story::{Work, call_of, change_of, pretty, works},
    },
    diff::Diff,
    hub::Hub,
    storage::{Outcome, Role},
};
use egui::{CornerRadius, Frame, Margin, RichText, Stroke, Ui, vec2};
use egui_phosphor::regular as icon;
use std::rc::Rc;

impl App {
    pub(super) fn conversation(&mut self, hub: &Hub, ui: &mut Ui, act: &mut Option<Act>) {
        let count = hub.desk.current.messages.len();
        let mut works = works(&hub.desk.current.messages, hub.desk.working_here()).into_iter().peekable();
        let mut index = 0;
        while index < count {
            match works.next_if(|work| work.steps.start == index) {
                Some(work) => {
                    index = work.steps.end;
                    self.work(hub, ui, work, count, act);
                }
                None => {
                    self.sized(hub, ui, index, count, act);
                    index += 1;
                }
            }
            if let Some(offer) = hub.desk.offer(&hub.desk.current, index - 1) {
                ui.add_enabled_ui(hub.desk.agent.idle(), |ui| offered(ui, offer, act));
            }
        }
    }

    fn work(&mut self, hub: &Hub, ui: &mut Ui, work: Work, count: usize, act: &mut Option<Act>) {
        ui.push_id(("work", work.steps.start), |ui| {
            ui.add_space(6.);
            let header = |ui: &mut Ui| theme::caption(ui, theme::weak(work.title).size(14.));
            theme::unfold(ui, "work", false, header, |ui| {
                for index in work.steps {
                    self.sized(hub, ui, index, count, act);
                }
            });
            ui.add_space(2.);
            ui.separator();
            ui.add_space(2.);
        });
    }

    pub(super) fn worked(&self, hub: &Hub, answer: usize) -> bool {
        answer > 0 && hub.desk.current.messages[answer - 1].role == Role::Tool
    }

    fn change_of(&mut self, hub: &Hub, index: usize) -> Option<Rc<Diff>> {
        let call = call_of(&hub.desk.current.messages, index)?;
        let id = call.id.clone();
        if let Some(diff) = self.cache.diffs.get(&id) {
            return Some(diff.clone());
        }
        let diff = Rc::new(change_of(call)?);
        self.cache.diffs.insert(id, diff.clone());
        Some(diff)
    }

    pub(super) fn tool(&mut self, hub: &Hub, ui: &mut Ui, index: usize) {
        let diff = self.change_of(hub, index);
        let message = &hub.desk.current.messages[index];
        let Some(result) = &message.tool else { return };
        let call = call_of(&hub.desk.current.messages, index);
        let kind = kinds::of(call.map_or("", |c| &c.name));
        let fine = result.outcome == Outcome::Ok;
        let (mark, color) = match result.outcome {
            Outcome::Ok => (picture(kind.mark), theme::c().weak),
            Outcome::Failed => (icon::WARNING, theme::c().warn),
            Outcome::Denied => (icon::PROHIBIT, theme::c().weak),
        };
        let readable = fine && kind.shape == Shape::Text;
        let arguments = call.map(|c| pretty(&c.arguments)).unwrap_or_default();
        let images = message.images.clone();
        let content = message.content.clone();
        let title = result.title.clone();
        let header = |ui: &mut Ui| {
            theme::caption(ui, RichText::new(mark).color(color).size(15.));
            theme::caption(ui, theme::weak(title).size(14.));
            if let Some(diff) = diff.as_ref().filter(|_| fine) {
                diff::counts(ui, diff);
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
                    Some(diff) => diff::show(ui, diff),
                    None if arguments.is_empty() => (),
                    None => code(ui, "Запрос", &arguments),
                }
                for name in &images {
                    self.picture(hub, ui, name, vec2(560., 360.));
                }
                if diff.is_none() || !fine {
                    code(ui, "Результат", content.trim());
                }
            });
        });
    }
}

/// Что можно сделать с законченной задачей.
fn offered(ui: &mut Ui, offer: Offer, act: &mut Option<Act>) {
    ui.add_space(4.);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8., 6.);
        if offer.files > 0 {
            let button = theme::second(ui, format!("{}  Вернуть как было", icon::ARROW_COUNTER_CLOCKWISE));
            let about = format!("Файлы станут такими, какими были до этой задачи. Сколько их: {}", offer.files);
            if button.on_hover_text(about).clicked() {
                *act = Some(Act::Undo(offer.task));
            }
        }
        if offer.teach {
            let button = theme::second(ui, format!("{}  Запомнить, как это делать", icon::PUZZLE_PIECE));
            let about = "Помощник запишет навык и в следующий раз сделает так же. Сначала покажет, что записал";
            if button.on_hover_text(about).clicked() {
                *act = Some(Act::Teach);
            }
        }
        if offer.done {
            ui.label(theme::weak("Файлы этой задачи возвращены").size(12.5));
        }
        if !offer.note.is_empty() {
            ui.label(theme::weak(offer.note).size(12.5));
        }
    });
}

fn picture(mark: Mark) -> &'static str {
    match mark {
        Mark::Terminal => icon::TERMINAL_WINDOW,
        Mark::File => icon::FILE_TEXT,
        Mark::Create => icon::FILE_PLUS,
        Mark::Edit => icon::PENCIL_SIMPLE_LINE,
        Mark::Search => icon::MAGNIFYING_GLASS,
        Mark::Folder => icon::FOLDER_OPEN,
        Mark::Trash => icon::TRASH,
        Mark::Memory => icon::BOOKMARK_SIMPLE,
        Mark::Globe => icon::GLOBE,
        Mark::Play => icon::PLAY_CIRCLE,
        Mark::Eye => icon::EYE,
        Mark::Pointer => icon::CURSOR_CLICK,
        Mark::Keyboard => icon::KEYBOARD,
        Mark::Window => icon::APP_WINDOW,
        Mark::Helpers => icon::USERS_THREE,
        Mark::Skill => icon::PUZZLE_PIECE,
        Mark::Phone => icon::DEVICE_MOBILE,
        Mark::Clock => icon::CLOCK,
        Mark::Other => icon::CHECK,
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
            framed(ui, |ui| diff::show(ui, &Diff::new(&old, &new)));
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
