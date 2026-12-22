use super::{App, Kind, Page, theme};
use crate::storage::ChatThread;
use egui::{Align, CornerRadius, Frame, Layout, Margin, RichText, ScrollArea, Sense, vec2};
use egui_phosphor::regular as icon;

fn age(chat: &ChatThread) -> &'static str {
    let day = |t: chrono::DateTime<chrono::Utc>| t.with_timezone(&chrono::Local).date_naive();
    match (day(chrono::Utc::now()) - day(chat.updated_at)).num_days() {
        _ if chat.pinned => "Закреплённые",
        ..=0 => "Сегодня",
        1 => "Вчера",
        2..=7 => "На этой неделе",
        _ => "Раньше",
    }
}

enum Act {
    Open(String),
    Pin(String),
    Rename(String, String),
    Export(String),
    Delete(String),
}

impl App {
    pub(super) fn sidebar(&mut self, ctx: &egui::Context) {
        let wide = ctx.content_rect().width() > 760.;
        egui::SidePanel::left("side")
            .exact_width(if wide { 250. } else { 180. })
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(theme::c().side).inner_margin(Margin::same(10)))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 2.;
                if row(ui, icon::NOTE_PENCIL, "Новый чат", false).clicked() {
                    self.open_chat(ChatThread::blank());
                }
                self.finder(ui);
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    let open = self.page == Page::Settings;
                    if row(ui, icon::GEAR, "Настройки", open).clicked() {
                        if open {
                            self.page = Page::Chat;
                        } else {
                            self.open_settings();
                        }
                    }
                    self.offer_update(ui);
                    ui.add_space(6.);
                    ui.with_layout(Layout::top_down(Align::Min), |ui| self.list(ui));
                });
            });
    }

    /// Новая версия: одно нажатие скачивает её и перезапускает приложение.
    fn offer_update(&mut self, ui: &mut egui::Ui) {
        let hint = "Скачается с GitHub, приложение перезапустится само. Чаты и модели останутся";
        let found = matches!(self.update.state(), crate::update::State::Found(_));
        let text = match self.job.as_ref().filter(|j| j.kind == Kind::Update) {
            Some(job) => format!("Обновляю · {:.0}%", job.part.unwrap_or(0.) * 100.),
            None if self.fresh.is_some() => "Перезапустить и обновить".into(),
            None if found => "Обновить приложение".into(),
            None => return,
        };
        if row(ui, icon::DOWNLOAD_SIMPLE, &text, false).on_hover_text(hint).clicked() {
            self.renew(ui.ctx());
        }
    }

    /// Поиск нужен, только когда чатов уже много.
    fn finder(&mut self, ui: &mut egui::Ui) {
        if self.chats.len() < 6 && self.search.is_empty() {
            self.matches.0.clear();
            return;
        }
        ui.add_space(4.);
        let hint = RichText::new(format!("{}  Найти чат", icon::MAGNIFYING_GLASS));
        ui.add(
            egui::TextEdit::singleline(&mut self.search)
                .hint_text(hint.color(theme::c().weak))
                .desired_width(f32::INFINITY)
                .background_color(theme::c().raised)
                .margin(Margin::symmetric(9, 7)),
        );
        let query = self.search.trim().to_lowercase();
        if query != self.matches.0 {
            let found = self.chats.iter().chain([&self.current]).filter(|c| c.contains(&query));
            self.matches = (query.clone(), found.map(|c| c.id.clone()).collect());
        }
    }

    fn list(&mut self, ui: &mut egui::Ui) {
        let mut act = None;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            // Открытый чат хранится отдельно, но в списке стоит на своём месте.
            let mut rows: Vec<&ChatThread> = self.chats.iter().collect();
            if !self.current.messages.is_empty() {
                rows.push(&self.current);
            }
            if !self.matches.0.is_empty() {
                rows.retain(|c| self.matches.1.contains(&c.id));
                if rows.is_empty() {
                    ui.add_space(12.);
                    ui.label(theme::weak("  Ничего не нашлось"));
                }
            }
            rows.sort_by_key(|c| std::cmp::Reverse((c.pinned, c.updated_at)));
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
                    let id = || chat.id.clone();
                    let pin = if chat.pinned { "Открепить" } else { "Закрепить" };
                    for (mark, name, choice) in [
                        (icon::PUSH_PIN, pin, Act::Pin(id())),
                        (icon::PENCIL_SIMPLE, "Переименовать", Act::Rename(id(), chat.title.clone())),
                        (icon::EXPORT, "Сохранить в файл", Act::Export(id())),
                        (icon::TRASH, "Удалить", Act::Delete(id())),
                    ] {
                        if ui.button(format!("{mark}  {name}")).clicked() {
                            act = Some(choice);
                            ui.close();
                        }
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
            Some(Act::Rename(id, title)) => self.renaming = Some((id, title)),
            Some(Act::Export(id)) => self.export(ui.ctx(), &id),
            Some(Act::Pin(id)) => self.change(&id, |chat| chat.pinned = !chat.pinned),
            None => (),
        }
        self.confirm(ui.ctx());
        self.rename(ui.ctx());
    }

    /// Меняет чат и сразу сохраняет его.
    fn change(&mut self, id: &str, change: impl FnOnce(&mut ChatThread)) {
        let mut chats = std::iter::once(&mut self.current).chain(&mut self.chats);
        let Some(chat) = chats.find(|c| c.id == id) else { return };
        change(chat);
        let result = self.store.save_chat(chat);
        self.report(|_| result);
    }

    fn rename(&mut self, ctx: &egui::Context) {
        let Some((id, mut title)) = self.renaming.take() else { return };
        let mut done = None;
        let modal = egui::Modal::new("rename".into()).show(ctx, |ui| {
            ui.set_width(340.);
            ui.label(theme::title("Название чата", 17.));
            let field = ui.add(
                egui::TextEdit::singleline(&mut title)
                    .char_limit(80)
                    .desired_width(f32::INFINITY)
                    .margin(Margin::symmetric(9, 7)),
            );
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if !enter {
                field.request_focus();
            }
            ui.add_space(4.);
            ui.horizontal(|ui| {
                if theme::primary(ui, "Сохранить").clicked() || enter {
                    done = Some(true);
                }
                if ui.button("Отмена").clicked() {
                    done = Some(false);
                }
            });
        });
        match done.or(modal.should_close().then_some(false)) {
            Some(true) if !title.trim().is_empty() => {
                self.change(&id, |chat| chat.title = title.trim().to_owned())
            }
            Some(_) => (),
            None => self.renaming = Some((id, title)),
        }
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
                if ui.button(RichText::new("Удалить").color(theme::c().bad)).clicked() {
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
            let fill = if selected { theme::c().raised } else { theme::c().hover.gamma_multiply(0.6) };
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
        ui.painter().galley(at, galley, theme::c().text);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}
