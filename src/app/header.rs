use super::{App, Page, sidebar, theme};
use crate::storage::ChatThread;
use egui::{Frame, Margin, Popup, RichText};
use egui_phosphor::regular as icon;

impl App {
    pub(super) fn header(&mut self, ctx: &egui::Context) {
        let hidden = !self.settings.sidebar;
        let titled = self.page == Page::Chat && !self.current.messages.is_empty();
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
                            self.settings.sidebar = true;
                        }
                        if theme::quiet(ui, icon::NOTE_PENCIL, "Новый чат (Ctrl+N)").clicked() {
                            self.open_chat(ChatThread::blank());
                        }
                    }
                    if titled {
                        let label = format!("{}  {}", self.current.title, icon::CARET_DOWN);
                        let button = theme::ghost(ui, RichText::new(label), "");
                        Popup::menu(&button).show(|ui| sidebar::menu(ui, &self.current, &mut act));
                    }
                });
            });
        if let Some(act) = act {
            self.act(ctx, act);
        }
    }
}
