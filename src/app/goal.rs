use super::{App, theme};
use crate::{
    desk::story::{self, Goal},
    hub::Hub,
};
use egui::{Align, Layout, Margin, RichText, Ui, WidgetText};
use egui_phosphor::regular as icon;

pub(super) const RESUME: &str = "Помощник продолжит с того места, где остановился";

impl App {
    pub(super) fn goal(&mut self, hub: &mut Hub, ui: &mut Ui) {
        let Some(goal) = story::goal(&hub.desk, &hub.desk.current) else { return };
        let id = hub.desk.current.id.clone();
        let (mut resume, mut drop) = (false, false);
        theme::card().inner_margin(Margin::symmetric(14, 8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                let hint = if goal.paused { "Убрать, продолжать не нужно" } else { "Закончить без проверки в конце" };
                drop = theme::quiet(ui, icon::X, hint).clicked();
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    ui.push_id(&id, |ui| shown(ui, &goal));
                    ui.horizontal(|ui| {
                        if goal.paused {
                            resume = theme::second(ui, "Продолжить").on_hover_text(RESUME).clicked();
                        }
                        if let Some(rest) = goal.rest() {
                            ui.add(egui::Label::new(theme::weak(rest)).truncate());
                        }
                    });
                });
            });
        });
        if resume {
            hub.report(|hub| hub.desk.resume(&id));
        }
        if drop {
            hub.report(|hub| hub.desk.aim(&id, false));
        }
    }
}

fn shown(ui: &mut Ui, goal: &Goal) {
    let header = |ui: &mut Ui| {
        let progress = theme::weak(goal.progress());
        let galley = WidgetText::from(progress.clone()).into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Body,
        );
        theme::caption(ui, RichText::new(icon::TARGET).color(theme::c().accent).size(15.));
        let room = ui.available_width() - galley.size().x - 30.;
        ui.scope(|ui| {
            ui.set_max_width(room.max(60.));
            theme::caption(ui, RichText::new(&goal.text).color(theme::c().text).size(14.));
        });
        theme::caption(ui, progress);
    };
    let planned = !goal.points.is_empty();
    let name = if planned { "plan" } else { "goal" };
    theme::unfold(ui, name, planned, header, |ui| {
        ui.add_space(4.);
        theme::scroll("goal", 190.).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(theme::weak(&goal.text)).wrap());
            for (point, done) in &goal.points {
                ui.horizontal_top(|ui| {
                    let (mark, color, text) = if *done {
                        (icon::CHECK_CIRCLE, theme::c().accent, theme::c().weak)
                    } else {
                        (icon::CIRCLE, theme::c().weak, theme::c().text)
                    };
                    ui.label(RichText::new(mark).color(color).size(15.));
                    let text = RichText::new(point).size(13.5).color(text);
                    ui.add(egui::Label::new(text).wrap());
                });
            }
        });
    });
}
