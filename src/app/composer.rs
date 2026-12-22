use super::{App, Kind, Page, sidebar::Line, theme};
use crate::{agent::State, storage::Mode};
use egui::{
    Align, CornerRadius, Frame, Key, KeyboardShortcut, Layout, Margin, Modifiers, Popup, RichText,
    Stroke, Ui, vec2,
};
use egui_phosphor::regular as icon;

const INPUT: &str = "input";

fn small(text: &str) -> RichText {
    RichText::new(text).size(13.)
}

fn mode(mode: Mode) -> (&'static str, &'static str, &'static str) {
    match mode {
        Mode::Chat => (icon::CHAT_CIRCLE, "Разговор", "Без доступа к компьютеру"),
        Mode::Ask => (icon::HAND, "Спрашивать", "Смотрит сам, перед изменениями спросит"),
        Mode::Auto => (icon::LIGHTNING, "Сам", "Делает без вопросов, кроме опасного"),
    }
}

impl App {
    pub(super) fn composer(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("composer")
            .show_separator_line(false)
            .frame(Frame::new().fill(theme::c().back).inner_margin(Margin { left: 0, right: 0, top: 4, bottom: 8 }))
            .show(ctx, |ui| theme::column(ui, |ui| self.compose(ui)));
    }

    pub(super) fn compose(&mut self, ui: &mut Ui) {
        self.notices(ui);
        self.commands(ui);
        ui.spacing_mut().item_spacing.y = 4.;
        let id = egui::Id::new(INPUT);
        let typing = ui.memory(|m| m.has_focus(id));
        let lit = ui.ctx().animate_bool_with_time(id.with("edge"), typing, 0.15);
        let edge = theme::blend(theme::c().line, theme::c().weak, 0.45 * lit);
        Frame::new()
            .fill(theme::c().field)
            .stroke(Stroke::new(1_f32, edge))
            .corner_radius(CornerRadius::same(20))
            .inner_margin(Margin { left: 16, right: 9, top: 13, bottom: 8 })
            .show(ui, |ui| {
                if self.listening(ui) {
                    self.focus = true;
                } else {
                    self.previews(ui);
                    self.field(ui);
                }
                ui.add_space(4.);
                ui.horizontal(|ui| self.controls(ui));
            });
        ui.horizontal(|ui| self.place_row(ui));
    }

    fn place_row(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.x = 2.;
        ui.add_space(6.);
        let (mark, name, about) = mode(self.desk.settings.mode);
        let button = theme::quiet(ui, small(&format!("{mark}  {name}  {}", icon::CARET_DOWN)), about);
        Popup::menu(&button).show(|ui| {
            ui.set_width(300.);
            for option in [Mode::Chat, Mode::Ask, Mode::Auto] {
                let (mark, name, about) = mode(option);
                let chosen = option == self.desk.settings.mode;
                if theme::item(ui, mark, name, about, chosen) {
                    self.desk.settings.mode = option;
                    ui.close();
                }
            }
        });
        if self.desk.settings.mode != Mode::Chat {
            let own = self.desk.project_of(&self.desk.current).is_some();
            self.place(ui, if own { Kind::PickProject } else { Kind::PickFolder }, true);
        }
        self.attention(ui);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(6.);
            self.model_status(ui);
        });
    }

    fn suggested(&self) -> Vec<(String, String)> {
        let Some(start) = self.input.strip_prefix('/') else { return Vec::new() };
        if start.contains(char::is_whitespace) {
            return Vec::new();
        }
        let start = start.to_lowercase();
        let fits = self.desk.skills.iter().filter(|skill| skill.name.contains(&start));
        fits.take(6).map(|skill| (skill.name.clone(), skill.about.clone())).collect()
    }

    fn commands(&mut self, ui: &mut Ui) {
        let found = self.suggested();
        if found.is_empty() {
            return;
        }
        let mut chosen = None;
        theme::card().inner_margin(Margin::same(6)).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.;
            for (index, (name, about)) in found.into_iter().enumerate() {
                let text = format!("/{name}   {}", crate::text::clip(&about, 90));
                let line = Line { selected: index == 0, ..Line::new(icon::PUZZLE_PIECE, &text) };
                if super::sidebar::row(ui, line).clicked() {
                    chosen = Some(name);
                }
            }
        });
        if let Some(name) = chosen {
            self.write(ui.ctx(), format!("/{name} "));
        }
    }

    pub(super) fn write(&mut self, ctx: &egui::Context, text: String) {
        let end = egui::text::CCursor::new(text.chars().count());
        let id = egui::Id::new(INPUT);
        let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
        state.store(ctx, id);
        self.input = text;
        self.focus = true;
    }

    pub(super) fn notices(&mut self, ui: &mut Ui) {
        if self.editing.is_some() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::PENCIL_SIMPLE).color(theme::c().weak));
                ui.label(theme::weak("Вы меняете сообщение. Всё, что идёт после него, исчезнет."));
                if theme::quiet(ui, icon::X, "Не менять (Esc)").clicked() {
                    self.cancel_edit();
                }
            });
        }
        if let Some(waiting) = self.desk.agent.addition.as_ref().filter(|_| self.desk.working_here()) {
            let when = match &self.desk.agent.state {
                _ if !self.desk.agent.helpers().is_empty() => "Учту, когда помощник договорит",
                State::Working(_) => "Учту сразу после этого действия",
                _ => "Отвечу следующим",
            };
            let line = waiting.content.split_whitespace().collect::<Vec<_>>().join(" ");
            let line = if line.is_empty() { "Картинка".to_owned() } else { crate::text::clip(&line, 90) };
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::CLOCK).color(theme::c().weak));
                ui.label(theme::weak(format!("{when}: «{line}»")));
                if theme::quiet(ui, icon::X, "Вернуть в поле ввода").clicked() {
                    self.unqueue();
                }
            });
        }
        if let Some(text) = self.notice.clone() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::INFO).color(theme::c().warn));
                ui.add(egui::Label::new(theme::weak(text)).wrap());
                if theme::quiet(ui, icon::X, "Скрыть").clicked() {
                    self.notice = None;
                }
            });
        }
        let blind = !self.attached.is_empty() && self.desk.missing_vision.is_some();
        let progress = self
            .job
            .as_ref()
            .filter(|j| j.kind == Kind::Vision)
            .map(|j| (j.label.clone(), j.part, j.stop.clone()));
        if let Some((label, part, stop)) = progress {
            ui.horizontal(|ui| {
                ui.label(theme::weak(format!("Скачиваю зрение · {label}")));
                theme::progress(ui, "vision", part.unwrap_or(0.), 160.);
                if theme::quiet(ui, icon::X, "Отменить").clicked() {
                    stop.store(true, std::sync::atomic::Ordering::Release);
                }
            });
        } else if blind && let Some(asset) = self.desk.missing_vision {
            ui.horizontal(|ui| {
                ui.label(theme::weak("Чтобы модель увидела картинку, нужен модуль зрения."));
                if theme::second(ui, format!("Скачать {} МБ", asset.bytes / 1_000_000)).clicked() {
                    self.install_vision(ui.ctx());
                }
            });
        } else if !self.attached.is_empty()
            && self.desk.agent.host.ready().is_some_and(|r| !r.vision)
        {
            ui.label(theme::weak("Эта модель не видит картинки. Для них подойдёт модель со зрением."));
        }
    }

    fn previews(&mut self, ui: &mut Ui) {
        if self.attached.is_empty() {
            return;
        }
        let mut remove = None;
        ui.horizontal_wrapped(|ui| {
            for (i, name) in self.attached.clone().iter().enumerate() {
                self.picture(ui, name, vec2(90., 64.));
                if theme::quiet(ui, icon::X, "Убрать").clicked() {
                    remove = Some(i);
                }
            }
        });
        if let Some(i) = remove {
            let name = self.attached.remove(i);
            self.desk.forget_picture(&name);
        }
    }

    fn field(&mut self, ui: &mut Ui) {
        let id = egui::Id::new(INPUT);
        let send = ui.memory(|m| m.has_focus(id))
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        let least = if self.desk.current.messages.is_empty() { 2 } else { 1 };
        let lines = self.input.lines().count().clamp(least, 9);
        let hint = match &self.desk.agent.state {
            State::Asking(_) if self.desk.working_here() => "Разрешите действие или напишите, как сделать иначе",
            _ if self.desk.working_here() => "Можно поправить или дополнить прямо сейчас",
            _ if self.desk.skills.is_empty() => "Напишите, что сделать",
            _ => "Напишите, что сделать, или / для навыков",
        };
        theme::scroll("input", 200.).show(ui, |ui| {
            let edit = egui::TextEdit::multiline(&mut self.input)
                .id(id)
                .frame(false)
                .desired_width(f32::INFINITY)
                .desired_rows(lines)
                .return_key(KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter))
                .margin(Margin::ZERO)
                .hint_text(RichText::new(hint).color(theme::c().weak));
            let response = ui.add(edit);
            if response.changed() && self.desk.agent.host.status == crate::host::Status::Off {
                self.desk.start_model();
            }
            if std::mem::take(&mut self.focus) {
                response.request_focus();
            }
        });
        if send {
            let typed = self.input.strip_prefix('/').unwrap_or_default();
            let exact = self.desk.skills.iter().any(|skill| skill.name == typed);
            match self.suggested().into_iter().next() {
                Some((name, _)) if !exact => self.write(ui.ctx(), format!("/{name} ")),
                _ => self.send(),
            }
        }
    }

    fn controls(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.x = 2.;
        self.plus(ui);
        ui.spacing_mut().button_padding = vec2(8., 6.);
        let hint = "Рассуждать перед ответом. Дольше, но точнее";
        theme::check(ui, &mut self.desk.settings.think, format!("{}  Думать", icon::BRAIN), hint);
        theme::check(
            ui,
            &mut self.desk.settings.web,
            format!("{}  Поиск", icon::GLOBE),
            "Искать в интернете, когда это нужно. Запрос уходит поисковому сервису, остальной разговор остаётся здесь",
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let ready = !self.input.trim().is_empty() || !self.attached.is_empty();
            if self.talk.listening() {
                if round(ui, icon::CHECK, true, "Готово").clicked() {
                    self.talk_button();
                }
                ui.add_space(4.);
                return self.model_button(ui);
            }
            if self.desk.agent.idle() {
                if round(ui, icon::ARROW_UP, ready, "Отправить").clicked() && ready {
                    self.send();
                }
            } else if self.desk.working_here() {
                if round(ui, icon::STOP, true, "Остановить (Esc)").clicked() {
                    self.halt("Остановлено");
                }
                if ready && round(ui, icon::ARROW_UP, true, "Дополнить задачу").clicked() {
                    self.send();
                }
            } else {
                round(ui, icon::ARROW_UP, false, "Помощник занят в другом чате");
            }
            self.microphone(ui);
            ui.add_space(4.);
            self.model_button(ui);
        });
    }

    fn plus(&mut self, ui: &mut Ui) {
        let plus = theme::quiet(ui, RichText::new(icon::PLUS).size(17.), "Файлы и навыки");
        let mut chosen = None;
        Popup::menu(&plus).show(|ui| {
            ui.set_width(320.);
            let about = "Снимок экрана можно вставить через Ctrl+V";
            if theme::item(ui, icon::PAPERCLIP, "Файл или картинка", about, false) {
                self.pick(ui.ctx(), Kind::PickFiles);
                ui.close();
            }
            for skill in self.desk.skills.iter().take(6) {
                let about = crate::text::clip(&skill.about, 80);
                if theme::item(ui, icon::PUZZLE_PIECE, &skill.name, &about, false) {
                    chosen = Some(skill.name.clone());
                    ui.close();
                }
            }
            let about = "Готовые навыки: сайты, Excel, Unity, Blender";
            if theme::item(ui, icon::STOREFRONT, "Плагины", about, false) {
                self.page = Page::Plugins;
                ui.close();
            }
        });
        if let Some(name) = chosen {
            self.write(ui.ctx(), format!("/{name} {}", self.input));
        }
    }
}

fn round(ui: &mut Ui, mark: &str, active: bool, hint: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(32., 32.), egui::Sense::click());
    let c = theme::c();
    let lit = ui.ctx().animate_bool_with_time(response.id.with("on"), active, 0.15);
    let heat = theme::heat(ui, response.id) * lit;
    let fill = theme::blend(theme::blend(c.hover, c.accent, lit), c.on_accent, 0.14 * heat.min(1.));
    let text = theme::blend(c.weak, c.on_accent, lit);
    ui.painter().circle_filled(rect.center(), 16. - (heat - 1.).max(0.) * 2., fill);
    if mark == icon::STOP {
        let square = egui::Rect::from_center_size(rect.center(), vec2(11., 11.));
        ui.painter().rect_filled(square, CornerRadius::same(2), text);
    } else {
        let font = egui::FontId::proportional(17.);
        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, mark, font, text);
    }
    let cursor = if active { egui::CursorIcon::PointingHand } else { egui::CursorIcon::Default };
    response.on_hover_cursor(cursor).on_hover_text(hint)
}
