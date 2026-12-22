use super::{App, Kind, Page, theme};
use crate::storage::ChatThread;
use egui::{Align, CornerRadius, Frame, Layout, Margin, Popup, RichText, ScrollArea, Sense, Ui, vec2};
use egui_phosphor::regular as icon;

pub(super) enum Act {
    Open(String),
    Pin(String),
    Rename(String, String),
    Export(String),
    Delete(String),
}

pub(super) fn menu(ui: &mut Ui, chat: &ChatThread, act: &mut Option<Act>) {
    let id = || chat.id.clone();
    let pin = if chat.pinned { "Открепить" } else { "Закрепить" };
    ui.set_width(190.);
    for (mark, name, choice) in [
        (icon::PUSH_PIN, pin, Act::Pin(id())),
        (icon::PENCIL_SIMPLE, "Переименовать", Act::Rename(id(), chat.title.clone())),
        (icon::EXPORT, "Сохранить в файл", Act::Export(id())),
        (icon::TRASH, "Удалить", Act::Delete(id())),
    ] {
        let button = egui::Button::new(format!("{mark}  {name}"))
            .fill(egui::Color32::TRANSPARENT)
            .right_text("");
        if ui.add_sized([ui.available_width(), 32.], button).clicked() {
            *act = Some(choice);
            ui.close();
        }
    }
}

fn ago(chat: &ChatThread) -> String {
    let minutes = (chrono::Utc::now() - chat.updated_at).num_minutes().max(0);
    match minutes {
        0 => "сейчас".into(),
        1..60 => format!("{minutes} мин"),
        60..1440 => format!("{} ч", minutes / 60),
        1440..10080 => format!("{} д", minutes / 1440),
        10080..43200 => format!("{} нед", minutes / 10080),
        _ => format!("{} мес", minutes / 43200),
    }
}

impl App {
    pub(super) fn sidebar(&mut self, ctx: &egui::Context) {
        if !self.settings.sidebar {
            return;
        }
        let wide = ctx.content_rect().width() > 760.;
        egui::SidePanel::left("side")
            .exact_width(if wide { 260. } else { 190. })
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(theme::c().side).inner_margin(Margin::same(8)))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 1.;
                ui.horizontal(|ui| {
                    ui.add_space(4.);
                    if let Some(brand) = &self.brand {
                        ui.add(egui::Image::new(brand).fit_to_exact_size(vec2(22., 22.)));
                    }
                    ui.label(theme::headline("LocalPC Agent", 16.));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let hint = "Скрыть список чатов (Ctrl+B)";
                        if theme::quiet(ui, icon::SIDEBAR_SIMPLE, hint).clicked() {
                            self.settings.sidebar = false;
                        }
                    });
                });
                ui.add_space(8.);
                let new = row(ui, icon::NOTE_PENCIL, "Новый чат", "", false);
                if new.on_hover_text("Ctrl+N").clicked() {
                    self.open_chat(ChatThread::blank());
                }
                self.finder(ui);
                self.link_to(ui, icon::PUZZLE_PIECE, "Плагины", Page::Plugins);
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    self.link_to(ui, icon::GEAR, "Настройки", Page::Settings);
                    self.offer_update(ui);
                    ui.add_space(6.);
                    ui.with_layout(Layout::top_down(Align::Min), |ui| self.list(ui));
                });
            });
    }

    fn link_to(&mut self, ui: &mut Ui, mark: &str, name: &str, page: Page) {
        let open = self.page == page;
        if row(ui, mark, name, "", open).clicked() {
            match page {
                _ if open => self.page = Page::Chat,
                Page::Settings => self.open_settings(),
                page => self.page = page,
            }
        }
    }

    fn offer_update(&mut self, ui: &mut Ui) {
        let hint = "Скачается с GitHub, приложение перезапустится само. Чаты и модели останутся";
        let found = matches!(self.update.state(), crate::update::State::Found(_));
        let text = match self.job.as_ref().filter(|j| j.kind == Kind::Update) {
            Some(job) => format!("Обновляю · {:.0}%", job.part.unwrap_or(0.) * 100.),
            None if self.fresh.is_some() => "Перезапустить и обновить".into(),
            None if found => "Обновить приложение".into(),
            None => return,
        };
        if row(ui, icon::DOWNLOAD_SIMPLE, &text, "", false).on_hover_text(hint).clicked() {
            self.renew(ui.ctx());
        }
    }

    fn finder(&mut self, ui: &mut Ui) {
        if !self.searching && self.search.is_empty() {
            self.matches.0.clear();
            let button = row(ui, icon::MAGNIFYING_GLASS, "Поиск", "", false);
            self.searching = button.on_hover_text("Ctrl+K").clicked();
            return;
        }
        let field = ui.add(
            egui::TextEdit::singleline(&mut self.search)
                .hint_text(RichText::new("Найти чат").color(theme::c().weak))
                .desired_width(f32::INFINITY)
                .margin(Margin::symmetric(10, 7)),
        );
        if field.has_focus() {
            self.searching = true;
        } else if field.lost_focus() {
            self.searching = false;
        } else if self.searching {
            field.request_focus();
        }
        let query = self.search.trim().to_lowercase();
        if query != self.matches.0 {
            let found = self.chats.iter().chain([&self.current]).filter(|c| c.contains(&query));
            self.matches = (query.clone(), found.map(|c| c.id.clone()).collect());
        }
    }

    fn list(&mut self, ui: &mut Ui) {
        let mut act = None;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let mut rows: Vec<&ChatThread> = self.chats.iter().collect();
            if !self.current.messages.is_empty() {
                rows.push(&self.current);
            }
            if !self.matches.0.is_empty() {
                rows.retain(|c| self.matches.1.contains(&c.id));
                if rows.is_empty() {
                    ui.add_space(12.);
                    ui.label(theme::weak("   Ничего не нашлось"));
                }
            }
            rows.sort_by_key(|c| std::cmp::Reverse((c.pinned, c.updated_at)));
            let mut group = "";
            for chat in rows {
                let this = if chat.pinned { "Закреплённые" } else { "Чаты" };
                if this != group {
                    group = this;
                    ui.add_space(14.);
                    ui.label(theme::weak(format!("   {this}")).size(12.));
                    ui.add_space(3.);
                }
                let selected = chat.id == self.current.id && self.page == Page::Chat;
                let busy = !self.agent.idle() && self.agent.chat_id == chat.id;
                let mark = if busy { icon::CIRCLE_NOTCH } else { "" };
                chat_row(ui, mark, chat, selected, &mut act);
            }
        });
        if let Some(act) = act {
            self.act(ui.ctx(), act);
        }
    }

    pub(super) fn act(&mut self, ctx: &egui::Context, act: Act) {
        match act {
            Act::Open(id) if id == self.current.id => self.page = Page::Chat,
            Act::Open(id) => {
                if let Some(i) = self.chats.iter().position(|c| c.id == id) {
                    let chat = self.chats.remove(i);
                    self.open_chat(chat);
                }
            }
            Act::Delete(id) => self.confirm_delete = Some(id),
            Act::Rename(id, title) => self.renaming = Some((id, title)),
            Act::Export(id) => self.export(ctx, &id),
            Act::Pin(id) => self.change(&id, |chat| chat.pinned = !chat.pinned),
        }
    }

    fn change(&mut self, id: &str, change: impl FnOnce(&mut ChatThread)) {
        let mut chats = std::iter::once(&mut self.current).chain(&mut self.chats);
        let Some(chat) = chats.find(|c| c.id == id) else { return };
        change(chat);
        let result = self.store.save_chat(chat);
        self.report(|_| result);
    }

    pub(super) fn rename(&mut self, ctx: &egui::Context) {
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

    pub(super) fn confirm(&mut self, ctx: &egui::Context) {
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

fn chat_row(ui: &mut Ui, mark: &str, chat: &ChatThread, selected: bool, act: &mut Option<Act>) {
    let area = egui::Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), ROW));
    let id = ui.id().with(&chat.id);
    let corner = area.right_center() - vec2(17., 0.);
    let spot = egui::Rect::from_center_size(corner, vec2(24., 24.));
    let over = ui.rect_contains_pointer(area);
    let open = Popup::is_id_open(ui.ctx(), id);
    let show = over || open;
    let note = if show { "   ".to_owned() } else { ago(chat) };
    let response = row(ui, mark, &chat.title, &note, selected || open);
    if response.clicked() {
        *act = Some(Act::Open(chat.id.clone()));
    }
    response.context_menu(|ui| menu(ui, chat, act));
    let more = ui.interact(spot, id.with("more"), Sense::click());
    if show {
        let color = if more.hovered() || open { theme::c().text } else { theme::c().weak };
        let font = egui::FontId::proportional(18.);
        ui.painter().text(corner, egui::Align2::CENTER_CENTER, icon::DOTS_THREE, font, color);
    }
    Popup::menu(&more).id(id).show(|ui| menu(ui, chat, act));
}

const ROW: f32 = 32.;

pub(super) fn row(ui: &mut Ui, mark: &str, text: &str, note: &str, selected: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    if ui.is_rect_visible(rect) {
        let c = theme::c();
        if selected || response.hovered() {
            let fill = if selected { c.hover.gamma_multiply(0.85) } else { c.hover.gamma_multiply(0.5) };
            ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
        }
        let center = |galley: &egui::Galley| rect.center().y - galley.size().y / 2.;
        let note = ui.painter().layout_no_wrap(
            note.to_owned(),
            egui::FontId::proportional(12.),
            c.weak,
        );
        let mut left = rect.left() + 10.;
        if !mark.is_empty() {
            let font = egui::FontId::proportional(16.);
            let mark = ui.painter().layout_no_wrap(mark.to_owned(), font, c.weak);
            ui.painter().galley(egui::pos2(left, center(&mark)), mark, c.weak);
            left += 26.;
        }
        let right = rect.right() - 10. - note.size().x;
        let galley = egui::WidgetText::from(RichText::new(text).size(14.)).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            right - left - 8.,
            egui::TextStyle::Body,
        );
        let at = egui::pos2(left, center(&galley));
        ui.painter().galley(at, galley, c.text);
        ui.painter().galley(egui::pos2(right, center(&note)), note, c.weak);
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text));
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}
