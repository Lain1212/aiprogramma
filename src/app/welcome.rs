use super::{App, Page, sidebar, theme};
use crate::storage::{Mode, Project};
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
        if self.desk.settings.model_path.is_empty() {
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
        let project = self.desk.project_of(&self.desk.current).cloned();
        ui.vertical_centered(|ui| match &project {
            Some(project) => self.project_card(ui, project),
            None => _ = ui.label(theme::headline(greeting(), 34.)),
        });
        ui.add_space(18.);
        theme::column(ui, |ui| {
            self.compose(ui);
            if self.input.is_empty() && project.is_none() {
                ui.add_space(10.);
                self.ideas(ui);
            }
        });
    }

    fn project_card(&mut self, ui: &mut Ui, project: &Project) {
        let name = crate::text::clip(&project.name, 44);
        ui.label(theme::headline(&name, 34.));
        let wishes = project.wishes.split_whitespace().collect::<Vec<_>>().join(" ");
        let about = match wishes.as_str() {
            "" => "Новый чат проекта. Добавьте указания, и помощник учтёт их в каждом чате.".to_owned(),
            wishes => crate::text::clip(wishes, 110),
        };
        ui.label(theme::weak(about));
        if theme::quiet(ui, format!("{}  Настроить проект", icon::SLIDERS_HORIZONTAL), "").clicked() {
            self.draft_project(Some(&project.id));
        }
    }

    fn ideas(&mut self, ui: &mut Ui) {
        let computer = self.desk.settings.mode != Mode::Chat;
        let web = self.desk.settings.web;
        let ideas = [
            (computer, icon::FOLDER_OPEN, "Разобрать «Загрузки»", "Посмотри, что лежит в папке «Загрузки», и предложи, как всё разложить. Пока ничего не трогай."),
            (computer, icon::GAUGE, "Узнать, почему тормозит компьютер", "Проверь, что сейчас сильнее всего нагружает компьютер: процессор, память и диск. Объясни простыми словами и скажи, что можно закрыть."),
            (web, icon::GLOBE, "Найти свежие новости", "Найди главные новости про нейросети за последнюю неделю и коротко перескажи со ссылками."),
            (web && self.desk.settings.helpers > 1, icon::USERS_THREE, "Сравнить что-нибудь с помощниками", "Раздай помощникам и сравни три бесплатные программы для монтажа видео: возможности, требования к компьютеру, минусы."),
            (true, icon::PENCIL_SIMPLE, "Написать письмо", "Помоги написать вежливое письмо: "),
            (true, icon::LIGHTBULB, "Объяснить простыми словами", "Объясни простыми словами, как работает "),
        ];
        ui.spacing_mut().item_spacing.y = 1.;
        for (_, mark, name, text) in ideas.into_iter().filter(|idea| idea.0).take(4) {
            if sidebar::row(ui, sidebar::Line::new(mark, name)).clicked() {
                self.write(ui.ctx(), text.to_owned());
            }
        }
    }
}
