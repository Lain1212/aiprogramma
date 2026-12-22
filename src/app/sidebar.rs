use super::{App, Page, theme};
use crate::storage::ChatThread;
use egui::{Align, CornerRadius, Frame, Layout, Margin, RichText, ScrollArea, Sense, vec2};
use egui_phosphor::regular as icon;

fn age(chat: &ChatThread) -> &'static str {
    let day = |t: chrono::DateTime<chrono::Utc>| t.with_timezone(&chrono::Local).date_naive();
    match (day(chrono::Utc::now()) - day(chat.updated_at)).num_days() {
        ..=0 => "Сегодня",
        1 => "Вчера",
        2..=7 => "На этой неделе",
        _ => "Раньше",
    }
}

enum Act {
    Open(String),
    Delete(String),
}

impl App {
    pub(super) fn sidebar(&mut self, ctx: &egui::Context) {
        let wide = ctx.content_rect().width() > 760.;
        egui::SidePanel::left("side")
            .exact_width(if wide { 250. } else { 180. })
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(theme::SIDE).inner_margin(Margin::same(10)))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 2.;
                if row(ui, icon::NOTE_PENCIL, "Новый чат", false).clicked() {
                    self.open_chat(ChatThread::blank());
                }
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    let open = self.page == Page::Settings;
                    if row(ui, icon::GEAR, "Настройки", open).clicked() {
                        self.memory = self.store.read_memory();
                        self.page = if open { Page::Chat } else { Page::Settings };
                    }
                    if self.update.available()
                        && row(ui, icon::DOWNLOAD_SIMPLE, "Есть новая версия", false)
                            .on_hover_text("Скачать новый EXE и положить на место старого. Чаты и модели останутся")
                            .clicked()
                    {
                        ctx.open_url(egui::OpenUrl::new_tab(crate::update::LINK));
                    }
                    ui.add_space(6.);
                    ui.with_layout(Layout::top_down(Align::Min), |ui| self.list(ui));
                });
            });
    }

    fn list(&mut self, ui: &mut egui::Ui) {
        let mut act = None;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            // Открытый чат хранится отдельно, но в списке стоит на своём месте.
            let mut rows: Vec<&ChatThread> = self.chats.iter().collect();
            if !self.current.messages.is_empty() {
                rows.push(&self.current);
            }
            rows.sort_by_key(|c| std::cmp::Reverse(c.updated_at));
            let mut group = "";
            for chat in rows {
                let this = age(chat);
                if this != group {
                    group = this;
                    ui.add_space(12.);
                    ui.label(theme::weak(format!("  {this}")).size(12.));
                    ui.add_space(2.);
                }
                let selected = chat.id == self.current.id && self.page == Page::Chat;
                let busy = !self.agent.idle() && self.agent.chat_id == chat.id;
                let mark = if busy { icon::CIRCLE_NOTCH } else { "" };
                let response = row(ui, mark, &chat.title, selected);
                if response.clicked() {
                    act = Some(Act::Open(chat.id.clone()));
                }
                response.context_menu(|ui| {
                    if ui.button(format!("{}  Удалить", icon::TRASH)).clicked() {
                        act = Some(Act::Delete(chat.id.clone()));
                        ui.close();
                    }
                });
            }
        });
        match act {
            Some(Act::Open(id)) if id == self.current.id => self.page = Page::Chat,
            Some(Act::Open(id)) => {
                if let Some(i) = self.chats.iter().position(|c| c.id == id) {
                    let chat = self.chats.remove(i);
                    self.open_chat(chat);
                }
            }
            Some(Act::Delete(id)) => self.confirm_delete = Some(id),
            None => (),
        }
        self.confirm(ui.ctx());
    }

    fn confirm(&mut self, ctx: &egui::Context) {
        let Some(id) = self.confirm_delete.clone() else { return };
        let title = std::iter::once(&self.current)
            .chain(&self.chats)
            .find(|c| c.id == id)
            .map_or(String::new(), |c| c.title.clone());
        let mut answer = None;
        let modal = egui::Modal::new("delete".into()).show(ctx, |ui| {
            ui.set_width(340.);
            ui.label(theme::title("Удалить чат?", 17.));
            ui.label(theme::weak(format!("«{title}» удалится вместе с картинками. Вернуть его нельзя.")));
            ui.add_space(8.);
            ui.horizontal(|ui| {
                if ui.button(RichText::new("Удалить").color(theme::BAD)).clicked() {
                    answer = Some(true);
                }
                if ui.button("Отмена").clicked() {
                    answer = Some(false);
                }
            });
        });
        if modal.should_close() {
            answer = answer.or(Some(false));
        }
        if answer == Some(true) {
            if self.agent.chat_id == id {
                self.halt("Чат удалён");
            }
            let chat = if self.current.id == id {
                Some(std::mem::replace(&mut self.current, ChatThread::blank()))
            } else {
                self.chats.iter().position(|c| c.id == id).map(|i| self.chats.remove(i))
            };
            if let Some(chat) = chat {
                self.report(|app| app.store.delete_chat(&chat));
            }
            self.heights.clear();
        }
        if answer.is_some() {
            self.confirm_delete = None;
        }
    }
}

fn row(ui: &mut egui::Ui, mark: &str, text: &str, selected: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 34.), Sense::click());
    if ui.is_rect_visible(rect) {
        if selected || response.hovered() {
            let fill = if selected { theme::RAISED } else { theme::HOVER.gamma_multiply(0.6) };
            ui.painter().rect_filled(rect, CornerRadius::same(9), fill);
        }
        let label = if mark.is_empty() { text.to_owned() } else { format!("{mark}  {text}") };
        let galley = egui::WidgetText::from(RichText::new(label).size(14.)).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            rect.width() - 18.,
            egui::TextStyle::Body,
        );
        let at = egui::pos2(rect.left() + 9., rect.center().y - galley.size().y / 2.);
        ui.painter().galley(at, galley, theme::TEXT);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}
