//! «Мои навыки» на странице плагинов.
use super::{
    App, Page,
    plugins::{entry, heading},
    theme,
};
use crate::{
    hub::Hub,
    plugins::{Skill, own::Recipe},
};
use egui::{Popup, RichText, Ui};
use egui_phosphor::regular as icon;

enum Act {
    Switch(String, bool),
    Edit(String),
    Save(String, Recipe),
    Close,
    Remove(String),
    Try(String),
}

impl App {
    pub(super) fn own_skills(&mut self, hub: &mut Hub, ui: &mut Ui) {
        heading(ui, "Мои навыки");
        if hub.desk.own.skills.is_empty() {
            ui.label(theme::weak(
                "Помощник справился с задачей? Нажмите под ней «Запомнить, как это делать» или попросите об этом словами. Навык появится здесь.",
            ));
            return;
        }
        let mut act = None;
        theme::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            for (row, skill) in hub.desk.own.skills.iter().enumerate() {
                if row > 0 {
                    ui.separator();
                }
                self.own_skill(ui, skill, &mut act);
            }
        });
        if let Some(act) = act {
            self.correct(hub, ui.ctx(), act);
        }
    }

    fn own_skill(&mut self, ui: &mut Ui, skill: &Skill, act: &mut Option<Act>) {
        let name = &skill.name;
        entry(
            ui,
            name,
            |ui| {
                ui.label(theme::title(name, 15.));
                ui.add(egui::Label::new(theme::weak(&skill.about)).truncate());
            },
            |ui| {
                let mut on = skill.on;
                if theme::toggle(ui, &mut on, name).clicked() {
                    *act = Some(Act::Switch(name.clone(), on));
                }
                let more = theme::quiet(ui, RichText::new(icon::DOTS_THREE).size(18.), "");
                Popup::menu(&more).show(|ui| {
                    ui.set_width(210.);
                    ui.spacing_mut().item_spacing.y = 1.;
                    for (mark, title, choice) in [
                        (icon::CHAT_TEXT, "Попробовать в чате", Act::Try(name.clone())),
                        (icon::PENCIL_SIMPLE, "Поправить", Act::Edit(name.clone())),
                    ] {
                        if theme::item(ui, mark, title, "", false) {
                            *act = Some(choice);
                            ui.close();
                        }
                    }
                    if theme::danger(ui, icon::TRASH, "Удалить") {
                        *act = Some(Act::Remove(name.clone()));
                        ui.close();
                    }
                });
            },
        );
        if let Some((_, recipe)) = self.lesson.as_mut().filter(|(own, _)| own == name) {
            ui.add_space(6.);
            ui.label(theme::weak("Когда применять"));
            theme::notes(ui, "when", 80., &mut recipe.about, "В каких задачах он нужен");
            ui.label(theme::weak("Как делать"));
            theme::notes(ui, "steps", 320., &mut recipe.text, "Шаги по порядку");
            ui.horizontal(|ui| {
                if theme::primary(ui, "Сохранить").clicked() {
                    *act = Some(Act::Save(name.clone(), recipe.clone()));
                }
                if theme::second(ui, "Отменить").clicked() {
                    *act = Some(Act::Close);
                }
            });
        }
    }

    fn correct(&mut self, hub: &mut Hub, ctx: &egui::Context, act: Act) {
        hub.notice = None;
        match act {
            Act::Switch(name, on) => hub.report(|hub| hub.desk.switch_skill(&name, on)),
            Act::Edit(name) => match hub.desk.recipe(&name) {
                Ok(recipe) => self.lesson = Some((name, recipe)),
                Err(e) => hub.notice = Some(format!("{e:#}")),
            },
            Act::Save(name, recipe) => match hub.desk.correct_skill(&name, &recipe) {
                Ok(()) => self.lesson = None,
                Err(e) => hub.notice = Some(format!("{e:#}")),
            },
            Act::Close => self.lesson = None,
            Act::Remove(name) => hub.report(|hub| hub.desk.remove_skill(&name)),
            Act::Try(name) => {
                self.page = Page::Chat;
                self.write(hub, ctx, format!("/{name} "));
            }
        }
    }
}
