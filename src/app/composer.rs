//! Поле ввода и переключатели под ним.
use super::{App, Kind, theme};
use crate::{agent::State, storage::Mode};
use egui::{Align, CornerRadius, Frame, Key, KeyboardShortcut, Layout, Margin, Modifiers, RichText, Stroke, vec2};
use egui_phosphor::regular as icon;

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
            .frame(Frame::new().fill(theme::c().back).inner_margin(Margin { left: 0, right: 0, top: 4, bottom: 16 }))
            .show(ctx, |ui| theme::column(ui, |ui| self.compose(ui)));
    }

    fn compose(&mut self, ui: &mut egui::Ui) {
        self.notices(ui);
        Frame::new()
            .fill(theme::c().raised)
            .stroke(Stroke::new(1_f32, theme::c().line))
            .corner_radius(CornerRadius::same(18))
            .inner_margin(Margin { left: 14, right: 10, top: 11, bottom: 9 })
            .show(ui, |ui| {
                self.previews(ui);
                self.field(ui);
                ui.add_space(2.);
                ui.horizontal(|ui| self.controls(ui));
            });
    }

    fn notices(&mut self, ui: &mut egui::Ui) {
        if self.editing.is_some() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::PENCIL_SIMPLE).color(theme::c().weak));
                ui.label(theme::weak("Вы меняете сообщение. Всё, что идёт после него, исчезнет."));
                if theme::quiet(ui, icon::X, "Не менять (Esc)").clicked() {
                    self.cancel_edit();
                }
            });
        }
        if let Some(waiting) = self.agent.addition.as_ref().filter(|_| self.working_here()) {
            let when = match &self.agent.state {
                _ if !self.agent.helpers().is_empty() => "Учту, когда помощник договорит",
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
        // Предлагаем модуль зрения, только когда он действительно нужен.
        let blind = !self.attached.is_empty() && self.missing_vision.is_some();
        let progress = self
            .job
            .as_ref()
            .filter(|j| j.kind == Kind::Vision)
            .map(|j| (j.label.clone(), j.part, j.stop.clone()));
        if let Some((label, part, stop)) = progress {
            ui.horizontal(|ui| {
                ui.label(theme::weak(format!("Скачиваю зрение · {label}")));
                ui.add(egui::ProgressBar::new(part.unwrap_or(0.)).desired_width(160.).desired_height(6.));
                if theme::quiet(ui, icon::X, "Отменить").clicked() {
                    stop.store(true, std::sync::atomic::Ordering::Release);
                }
            });
        } else if blind && let Some(asset) = self.missing_vision {
            ui.horizontal(|ui| {
                ui.label(theme::weak("Чтобы модель увидела картинку, нужен модуль зрения."));
                if ui.button(format!("Скачать {} МБ", asset.bytes / 1_000_000)).clicked() {
                    self.install_vision(ui.ctx());
                }
            });
        } else if !self.attached.is_empty()
            && self.agent.host.ready().is_some_and(|r| !r.vision)
        {
            ui.label(theme::weak("Эта модель не видит картинки. Для них подойдёт модель со зрением."));
        }
    }

    fn previews(&mut self, ui: &mut egui::Ui) {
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
            if let Some(path) = self.store.image_path(&name) {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    fn field(&mut self, ui: &mut egui::Ui) {
        let id = egui::Id::new("input");
        // Enter отправляет, Shift+Enter переносит строку.
        let send = ui.memory(|m| m.has_focus(id))
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        let lines = self.input.lines().count().clamp(1, 9);
        let hint = match &self.agent.state {
            State::Asking(_) if self.working_here() => "Разрешите действие или напишите, как сделать иначе",
            _ if self.working_here() => "Можно поправить или дополнить прямо сейчас",
            _ => "Напишите сообщение",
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
            // Пока человек печатает, модель успевает загрузиться.
            if response.changed() && self.agent.host.status == crate::host::Status::Off {
                self.start_model();
            }
            if std::mem::take(&mut self.focus) {
                response.request_focus();
            }
        });
        if send {
            self.send();
        }
    }

    fn controls(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing.x = 2.;
        if theme::quiet(ui, icon::PLUS, "Прикрепить картинку или файл. Снимок экрана можно вставить через Ctrl+V")
            .clicked()
        {
            self.pick(ui.ctx(), Kind::PickFiles);
        }
        let (mark, name, about) = mode(self.settings.mode);
        let button = theme::quiet(ui, format!("{mark}  {name}"), about);
        egui::Popup::menu(&button).show(|ui| {
            ui.set_width(300.);
            for option in [Mode::Chat, Mode::Ask, Mode::Auto] {
                let (mark, name, about) = mode(option);
                let chosen = option == self.settings.mode;
                if choice(ui, mark, name, about, chosen) {
                    self.settings.mode = option;
                    ui.close();
                }
            }
        });
        if self.settings.mode != Mode::Chat {
            self.place(ui, Kind::PickFolder, true);
        }
        toggle(ui, &mut self.settings.think, icon::BRAIN, "Думать", "Рассуждать перед ответом. Дольше, но точнее");
        toggle(
            ui,
            &mut self.settings.web,
            icon::GLOBE,
            "Поиск",
            "Искать в интернете, когда это нужно. Запрос уходит поисковому сервису, остальной разговор остаётся здесь",
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let ready = !self.input.trim().is_empty() || !self.attached.is_empty();
            if self.agent.idle() {
                if round(ui, icon::ARROW_UP, ready, "Отправить").clicked() && ready {
                    self.send();
                }
            } else if self.working_here() {
                if round(ui, icon::STOP, true, "Остановить (Esc)").clicked() {
                    self.halt("Остановлено");
                }
                if ready && round(ui, icon::ARROW_UP, true, "Дополнить задачу").clicked() {
                    self.send();
                }
            } else {
                round(ui, icon::ARROW_UP, false, "Помощник занят в другом чате");
            }
        });
    }
}

fn toggle(ui: &mut egui::Ui, on: &mut bool, mark: &str, name: &str, hint: &str) {
    let color = if *on { theme::c().text } else { theme::c().weak };
    let button = egui::Button::new(RichText::new(format!("{mark}  {name}")).color(color))
        .fill(if *on { theme::c().hover } else { egui::Color32::TRANSPARENT });
    if ui.add(button).on_hover_text(hint).clicked() {
        *on = !*on;
    }
}

fn round(ui: &mut egui::Ui, mark: &str, active: bool, hint: &str) -> egui::Response {
    let (fill, text) =
        if active { (theme::c().text, theme::c().side) } else { (theme::c().hover, theme::c().weak) };
    let (rect, response) = ui.allocate_exact_size(vec2(34., 34.), egui::Sense::click());
    ui.painter().circle_filled(rect.center(), 17., fill);
    if mark == icon::STOP {
        let square = egui::Rect::from_center_size(rect.center(), vec2(11., 11.));
        ui.painter().rect_filled(square, CornerRadius::same(2), text);
    } else {
        let font = egui::FontId::proportional(17.);
        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, mark, font, text);
    }
    response.on_hover_text(hint)
}

pub(super) fn choice(ui: &mut egui::Ui, mark: &str, name: &str, about: &str, chosen: bool) -> bool {
    let fill = if chosen { theme::c().hover } else { egui::Color32::TRANSPARENT };
    let mut text = egui::text::LayoutJob::default();
    let font = |size| egui::FontId::proportional(size);
    text.append(&format!("{mark}  {name}\n"), 0., egui::TextFormat::simple(font(14.5), theme::c().text));
    text.append(about, 0., egui::TextFormat::simple(font(12.5), theme::c().weak));
    let button = egui::Button::new(text)
        .fill(fill)
        .wrap()
        .min_size(vec2(ui.available_width(), 46.))
        .right_text(if chosen { icon::CHECK } else { "" });
    ui.add(button).clicked()
}
