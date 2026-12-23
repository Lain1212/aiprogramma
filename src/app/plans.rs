use super::{App, Page, Tab, settings::section, theme};
use crate::{
    agenda::{Plan, Power, When, said},
    hub::{Hub, SNOOZE},
};
use egui::{Align, Align2, Area, Layout, Margin, Order, RichText, Ui, vec2};
use egui_phosphor::regular as icon;
use std::time::{Duration, Instant};

enum Act {
    Turn(u32, bool),
    Remove(u32),
    Chat(String),
}

fn mark(plan: &Plan) -> &'static str {
    match (&plan.order.when, plan.order.remind) {
        (When::Loaded, _) => icon::DOWNLOAD_SIMPLE,
        (When::Check(_), _) => icon::HOURGLASS_MEDIUM,
        (_, true) => icon::BELL,
        (_, false) => icon::ROBOT,
    }
}

fn row(ui: &mut Ui, plan: &Plan, act: &mut Option<Act>) {
    let now = chrono::Local::now();
    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.;
            ui.label(RichText::new(mark(plan)).size(20.).color(theme::c().weak));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let mut on = plan.on;
                if theme::toggle(ui, &mut on, &format!("Дело {}", plan.id)).clicked() {
                    *act = Some(Act::Turn(plan.id, on));
                }
                if theme::quiet(ui, icon::TRASH, "Удалить").clicked() {
                    *act = Some(Act::Remove(plan.id));
                }
                if !plan.chat.is_empty() && theme::quiet(ui, icon::CHAT_TEXT, "Что получилось в прошлый раз").clicked() {
                    *act = Some(Act::Chat(plan.chat.clone()));
                }
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.y = 3.;
                    ui.add(egui::Label::new(crate::text::clip(&plan.order.what, 200)).wrap());
                    let mut when = plan.order.when(now);
                    if plan.on && matches!(plan.order.when, When::Days { .. }) {
                        when.push_str(&format!(". Следующий раз {}", said(plan.next, now)));
                    }
                    if let Some(then) = plan.order.then {
                        when.push_str(&format!(". Потом {}", then.text()));
                    }
                    ui.add(egui::Label::new(theme::weak(when)).wrap());
                });
            });
        });
    });
}

impl App {
    pub(super) fn plans_tab(&mut self, hub: &mut Hub, ui: &mut Ui) {
        section(ui, "Расписание", "Скажите в чате, что и когда сделать. Программа начнёт сама, пока она запущена, хотя бы значком у часов.", |ui| {
            let plans = hub.desk.agent.agenda.plans();
            if plans.is_empty() {
                ui.label("Пока пусто. Попробуйте написать:");
                for example in [
                    "Напомни через 20 минут про чайник",
                    "Каждое утро в 9 собирай главные новости про игры",
                    "Когда игра докачается в Steam, выключи компьютер",
                ] {
                    ui.label(theme::weak(format!("«{example}»")));
                }
                return;
            }
            let mut act = None;
            for plan in plans {
                row(ui, plan, &mut act);
                ui.add_space(4.);
            }
            match act {
                Some(Act::Turn(id, on)) => {
                    hub.report(|hub| hub.desk.agent.agenda.turn(id, on, chrono::Utc::now()));
                }
                Some(Act::Remove(id)) => {
                    hub.report(|hub| hub.desk.agent.agenda.remove(id).map(drop));
                }
                Some(Act::Chat(id)) => self.visit(hub, &id),
                None => (),
            }
        });
        section(ui, "Когда компьютер включается", "", |ui| self.autostart_switch(hub, ui));
    }

    /// Напоминания поверх любой страницы.
    pub(super) fn cards(&mut self, hub: &mut Hub, ctx: &egui::Context) {
        if hub.plans.cards.is_empty() && hub.plans.leaving.is_none() {
            return;
        }
        let place = Area::new("cards".into())
            .order(Order::Foreground)
            .anchor(Align2::RIGHT_TOP, vec2(-16., 14.));
        place.show(ctx, |ui| {
            ui.set_width(330.);
            ui.spacing_mut().item_spacing.y = 8.;
            self.leaving(hub, ui);
            let mut gone = None;
            for (index, card) in hub.plans.cards.iter().enumerate() {
                let frame = theme::card().shadow(ui.style().visuals.popup_shadow);
                frame.inner_margin(Margin::same(16)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(icon::BELL).color(theme::c().accent));
                        ui.add(egui::Label::new(theme::weak(&card.title)).wrap());
                    });
                    ui.add(egui::Label::new(crate::text::clip(&card.text, 400)).wrap());
                    ui.add_space(4.);
                    ui.horizontal(|ui| {
                        if theme::primary(ui, "Понятно").clicked() {
                            gone = Some((index, false));
                        }
                        let later = format!("Ещё раз через {SNOOZE} минут");
                        if card.again && theme::second(ui, later).clicked() {
                            gone = Some((index, true));
                        }
                    });
                });
            }
            match gone {
                Some((index, true)) => hub.snooze(index),
                Some((index, false)) => hub.dismiss(index),
                None => (),
            }
        });
    }

    fn leaving(&mut self, hub: &mut Hub, ui: &mut Ui) {
        let Some(leaving) = hub.plans.leaving else { return };
        let left = leaving.at.saturating_duration_since(Instant::now());
        ui.ctx().request_repaint_after(Duration::from_millis(250));
        let what = match leaving.power {
            Power::Off => "Компьютер выключится",
            Power::Sleep => "Компьютер уснёт",
        };
        let frame = theme::card().shadow(ui.style().visuals.popup_shadow);
        frame.inner_margin(Margin::same(16)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::POWER).color(theme::c().warn));
                ui.label(format!("{what} через {} с", left.as_secs_f32().ceil()));
            });
            ui.label(theme::weak("Так вы просили в расписании."));
            ui.add_space(4.);
            if theme::primary(ui, "Не надо").clicked() {
                hub.plans.leaving = None;
                self.page = Page::Settings;
                self.tab = Tab::Plans;
            }
        });
    }
}
