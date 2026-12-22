use super::{App, Page, sidebar, theme};
use crate::storage::Mode;
use chrono::Timelike;
use egui::Ui;
use egui_phosphor::regular as icon;

fn greeting() -> &'static str {
    match chrono::Local::now().hour() {
        5..=11 => "Доброе утро",
        12..=17 => "Добрый день",
        18..=23 => "Добрый вечер",
        _ => "Чем займёмся?",
    }
}

impl App {
    pub(super) fn welcome(&mut self, ui: &mut Ui) {
        ui.add_space(((ui.available_height() - 400.) * 0.45).max(12.));
        if self.settings.model_path.is_empty() {
            ui.vertical_centered(|ui| {
                ui.label(theme::headline("Осталось выбрать модель", 32.));
                ui.label(theme::weak("Она скачается один раз и будет работать без интернета."));
                ui.add_space(12.);
                if theme::primary(ui, "Выбрать модель").clicked() {
                    self.page = Page::Models;
                }
            });
            ui.add_space(20.);
            return theme::column(ui, |ui| self.notices(ui));
        }
        ui.vertical_centered(|ui| ui.label(theme::headline(greeting(), 34.)));
        ui.add_space(18.);
        theme::column(ui, |ui| {
            self.compose(ui);
            if self.input.is_empty() {
                ui.add_space(10.);
                self.ideas(ui);
            }
        });
    }

    fn ideas(&mut self, ui: &mut Ui) {
        let computer = self.settings.mode != Mode::Chat;
        let web = self.settings.web;
        let ideas = [
            (computer, icon::FOLDER_OPEN, "Разобрать «Загрузки»", "Посмотри, что лежит в папке «Загрузки», и предложи, как всё разложить. Пока ничего не трогай."),
            (computer, icon::GAUGE, "Узнать, почему тормозит компьютер", "Проверь, что сейчас сильнее всего нагружает компьютер: процессор, память и диск. Объясни простыми словами и скажи, что можно закрыть."),
            (web, icon::GLOBE, "Найти свежие новости", "Найди главные новости про нейросети за последнюю неделю и коротко перескажи со ссылками."),
            (web && self.settings.helpers > 1, icon::USERS_THREE, "Сравнить что-нибудь с помощниками", "Раздай помощникам и сравни три бесплатные программы для монтажа видео: возможности, требования к компьютеру, минусы."),
            (true, icon::PENCIL_SIMPLE, "Написать письмо", "Помоги написать вежливое письмо: "),
            (true, icon::LIGHTBULB, "Объяснить простыми словами", "Объясни простыми словами, как работает "),
        ];
        ui.spacing_mut().item_spacing.y = 1.;
        for (_, mark, name, text) in ideas.into_iter().filter(|idea| idea.0).take(4) {
            if sidebar::row(ui, mark, name, "", false).clicked() {
                self.write(ui.ctx(), text.to_owned());
            }
        }
    }
}
