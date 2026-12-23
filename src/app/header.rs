use super::{App, Page, sidebar, theme};
use crate::hub::Hub;
use egui::{Frame, Margin, Popup, RichText};
use egui_phosphor::regular as icon;

impl App {
    pub(super) fn header(&mut self, hub: &mut Hub, ctx: &egui::Context) {
        let hidden = !hub.desk.settings.sidebar;
        let titled = self.page == Page::Chat && !hub.desk.current.messages.is_empty();
        if !hidden && !titled {
            return;
        }
        let mut act = None;
        egui::TopBottomPanel::top("header")
            .show_separator_line(false)
            .frame(Frame::new().fill(theme::c().back).inner_margin(Margin::symmetric(12, 8)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.;
                    if hidden {
                        let hint = "Показать список чатов (Ctrl+B)";
                        if theme::quiet(ui, icon::SIDEBAR_SIMPLE, hint).clicked() {
                            hub.desk.settings.sidebar = true;
                        }
                        if theme::quiet(ui, icon::NOTE_PENCIL, "Новый чат (Ctrl+N)").clicked() {
                            self.new_chat(hub, "");
                        }
                    }
                    let project = hub.desk.project_of(&hub.desk.current);
                    if let Some(project) = project.filter(|_| titled) {
                        let name = crate::text::clip(&project.name, 30);
                        let name = format!("{}  {name}", icon::FOLDER_SIMPLE);
                        if theme::quiet(ui, name, "Указания и папка проекта").clicked() {
                            act = Some(sidebar::Act::Project(Some(project.id.clone())));
                        }
                        ui.label(theme::weak("/"));
                    }
                    if titled {
                        let label = format!("{}  {}", hub.desk.current.title, icon::CARET_DOWN);
                        let button = theme::ghost(ui, RichText::new(label), "");
                        Popup::menu(&button).show(|ui| sidebar::menu(ui, &hub.desk.current, &hub.desk.projects, &mut act));
                    }
                });
            });
        if let Some(act) = act {
            self.act(hub, ctx, act);
        }
    }
}
