use super::{App, Kind, theme};
use crate::{paths, platform};
use egui::{Frame, RichText, ScrollArea, Ui};
use egui_phosphor::regular as icon;

fn section(ui: &mut Ui, title: &str, about: &str, body: impl FnOnce(&mut Ui)) {
    ui.add_space(18.);
    ui.label(theme::title(title, 16.));
    if !about.is_empty() {
        ui.label(theme::weak(about));
    }
    ui.add_space(2.);
    body(ui);
}

impl App {
    pub(super) fn settings_page(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().frame(Frame::new().fill(theme::BACK)).show(ctx, |ui| {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.add_space(40.);
                theme::column(ui, |ui| self.settings_body(ui));
                ui.add_space(40.);
            });
        });
    }

    fn settings_body(&mut self, ui: &mut Ui) {
        ui.label(theme::title("Настройки", 26.));
        section(ui, "Память", "Что помощник помнит о вас во всех чатах. Он дополняет её сам, когда вы просите запомнить.", |ui| {
            Frame::new()
                .fill(theme::SIDE)
                .corner_radius(10)
                .inner_margin(12)
                .show(ui, |ui| {
                    ScrollArea::vertical().id_salt("memory").max_height(220.).show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut self.memory)
                                .frame(false)
                                .desired_width(f32::INFINITY)
                                .desired_rows(5)
                                .hint_text("Пока пусто"),
                        );
                    });
                });
            let stored = self.store.read_memory();
            if stored != self.memory {
                ui.horizontal(|ui| {
                    if theme::primary(ui, "Сохранить").clicked() {
                        self.report(|app| app.store.save_memory(&app.memory));
                        self.agent.forget_instructions();
                    }
                    if ui.button("Отменить").clicked() {
                        self.memory = stored;
                    }
                });
            }
        });
        section(ui, "Рабочая папка", "Здесь помощник ищет и создаёт файлы, если вы не назвали другое место.", |ui| {
            ui.horizontal(|ui| {
                let shown = if self.settings.workspace.is_empty() {
                    format!("{} (рабочий стол)", crate::agent::policy::desktop().display())
                } else {
                    self.settings.workspace.clone()
                };
                ui.label(shown);
                if ui.button("Изменить").clicked() {
                    self.pick(ui.ctx(), Kind::PickFolder);
                }
                if !self.settings.workspace.is_empty() && ui.button("Рабочий стол").clicked() {
                    self.settings.workspace.clear();
                }
            });
        });
        section(ui, "Длина памяти разговора", "Чем больше, тем длиннее чат помнит модель, но тем больше нужно видеопамяти. Обычно лучше «Авто».", |ui| {
            let before = self.settings.context;
            ui.horizontal_wrapped(|ui| {
                for (value, name) in
                    [(0, "Авто"), (8192, "8 тысяч"), (16384, "16 тысяч"), (32768, "32 тысячи"), (65536, "64 тысячи")]
                {
                    theme::pill(ui, &mut self.settings.context, value, name);
                }
            });
            if before != self.settings.context && self.agent.host.running() {
                self.halt("Настройки модели изменились");
                self.agent.host.stop();
            }
        });
        section(ui, "Выключать модель без дела", "Освобождает память для игр и программ. С новым сообщением модель включится сама.", |ui| {
            ui.horizontal_wrapped(|ui| {
                for (value, name) in
                    [(5, "Через 5 минут"), (15, "Через 15 минут"), (60, "Через час"), (0, "Никогда")]
                {
                    theme::pill(ui, &mut self.settings.auto_stop_minutes, value, name);
                }
            });
        });
        section(ui, "Файлы", "Чаты, модели и движок лежат в одной папке. Чтобы удалить приложение, удалите её.", |ui| {
            ui.label(theme::weak(paths::root().display().to_string()));
            if !self.settings.model_path.is_empty() {
                let size = self.model_size().map_or(String::new(), |g| format!(" · {g:.1} ГБ"));
                ui.label(theme::weak(format!("Модель: {}{size}", self.settings.model_path)));
            }
            ui.horizontal(|ui| {
                if ui.button(format!("{}  Открыть папку", icon::FOLDER_OPEN)).clicked() {
                    self.report(|_| platform::open_path(paths::root()));
                }
                if paths::log().is_file()
                    && ui.button(format!("{}  Журнал модели", icon::FILE_TEXT)).clicked()
                {
                    self.report(|_| platform::open_path(&paths::log()));
                }
            });
            if !self.settings.llama_server_path.is_empty() {
                ui.horizontal(|ui| {
                    ui.label(theme::weak(format!("Свой движок: {}", self.settings.llama_server_path)));
                    if ui.button("Вернуть встроенный").clicked() {
                        self.settings.llama_server_path.clear();
                    }
                });
            }
        });
        if let Some(text) = &self.notice {
            ui.add_space(10.);
            ui.label(RichText::new(text).color(theme::BAD));
        }
        ui.add_space(20.);
        ui.label(theme::weak(format!("Версия {}", env!("CARGO_PKG_VERSION"))));
    }
}
