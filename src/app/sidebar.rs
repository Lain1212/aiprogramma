use super::{App, Kind, Page, theme};
use crate::storage::{ChatThread, Project};
use egui::{
    Align, CornerRadius, DragAndDrop, Frame, Id, Layout, Margin, Popup, Rect, RichText, ScrollArea,
    Sense, Stroke, Ui, emath::easing, pos2, vec2,
};
use egui_phosphor::regular as icon;

pub(super) enum Act {
    Open(String),
    Pin(String),
    Rename(String, String),
    Export(String),
    Delete(String),
    Move(String, String),
    Start(String),
    Fold(String),
    Project(Option<String>),
    Folder(String),
    Disband(String),
}

struct Dragged {
    chat: String,
    project: String,
    title: String,
}

pub(super) fn menu(ui: &mut Ui, chat: &ChatThread, projects: &[Project], act: &mut Option<Act>) {
    let id = || chat.id.clone();
    let mut chosen = None;
    ui.set_width(230.);
    ui.spacing_mut().item_spacing.y = 1.;
    let pin = if chat.pinned { "Открепить" } else { "Закрепить" };
    if theme::item(ui, icon::PUSH_PIN, pin, "", false) {
        chosen = Some(Act::Pin(id()));
    }
    if theme::item(ui, icon::PENCIL_SIMPLE, "Переименовать", "", false) {
        chosen = Some(Act::Rename(id(), chat.title.clone()));
    }
    if theme::item(ui, icon::EXPORT, "Сохранить в файл", "", false) {
        chosen = Some(Act::Export(id()));
    }
    if !projects.is_empty() {
        caption(ui, "Проект");
        theme::scroll("projects", 170.).min_scrolled_height(0.).show(ui, |ui| {
            for project in projects {
                let here = project.id == chat.project;
                if theme::item(ui, icon::FOLDER_SIMPLE, &project.name, "", here) && !here {
                    chosen = Some(Act::Move(id(), project.id.clone()));
                }
            }
        });
        if projects.iter().any(|project| project.id == chat.project)
            && theme::item(ui, icon::FOLDER_MINUS, "Убрать из проекта", "", false)
        {
            chosen = Some(Act::Move(id(), String::new()));
        }
        ui.add_space(6.);
    }
    if theme::danger(ui, icon::TRASH, "Удалить") {
        chosen = Some(Act::Delete(id()));
    }
    if chosen.is_some() {
        *act = chosen;
        ui.close();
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

fn caption(ui: &mut Ui, text: &str) -> Rect {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 38.), Sense::hover());
    let line = rect.with_min_y(rect.bottom() - 28.);
    let font = egui::FontId::proportional(12.);
    let at = line.left_center() + vec2(10., 0.);
    ui.painter().text(at, egui::Align2::LEFT_CENTER, text, font, theme::c().weak);
    line
}

impl App {
    pub(super) fn sidebar(&mut self, ctx: &egui::Context) {
        let id = Id::new("sidebar");
        let shown = ctx.animate_bool_with_time_and_easing(id, self.settings.sidebar, 0.2, easing::cubic_out);
        if shown == 0. {
            return;
        }
        let full = if ctx.content_rect().width() > 760. { 260. } else { 190. };
        egui::SidePanel::left("side")
            .exact_width((full * shown).round().max(1.))
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(theme::c().side))
            .show(ctx, |ui| {
                // Панель выезжает целиком, а не сжимается: её содержимое всегда полной ширины.
                let room = ui.max_rect();
                let left = pos2(room.right() - full, room.top());
                let place = Rect::from_min_size(left, vec2(full, room.height())).shrink(8.);
                let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(place));
                self.side(&mut inside);
            });
    }

    fn side(&mut self, ui: &mut Ui) {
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
        let new = row(ui, Line::new(icon::NOTE_PENCIL, "Новый чат"));
        if new.on_hover_text("Ctrl+N").clicked() {
            self.new_chat("");
        }
        self.finder(ui);
        self.link_to(ui, icon::PUZZLE_PIECE, "Плагины", Page::Plugins);
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            self.link_to(ui, icon::GEAR, "Настройки", Page::Settings);
            self.offer_update(ui);
            ui.add_space(6.);
            ui.with_layout(Layout::top_down(Align::Min), |ui| self.list(ui));
        });
    }

    fn link_to(&mut self, ui: &mut Ui, mark: &str, name: &str, page: Page) {
        let open = self.page == page;
        if row(ui, Line { selected: open, ..Line::new(mark, name) }).clicked() {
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
        if row(ui, Line::new(icon::DOWNLOAD_SIMPLE, &text)).on_hover_text(hint).clicked() {
            self.renew(ui.ctx());
        }
    }

    fn finder(&mut self, ui: &mut Ui) {
        if !self.searching && self.search.is_empty() {
            self.matches.0.clear();
            let button = row(ui, Line::new(icon::MAGNIFYING_GLASS, "Поиск"));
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
            rows.sort_by_key(|c| std::cmp::Reverse((c.pinned, c.updated_at)));
            if !self.matches.0.is_empty() {
                rows.retain(|c| self.matches.1.contains(&c.id));
                caption(ui, if rows.is_empty() { "Ничего не нашлось" } else { "Найдено" });
                for chat in rows {
                    self.chat_row(ui, chat, 0., &mut act);
                }
                return;
            }
            self.projects(ui, &rows, &mut act);
            let top = ui.cursor().top();
            let mut group = "";
            for chat in rows.into_iter().filter(|chat| self.project_of(chat).is_none()) {
                let this = if chat.pinned { "Закреплённые" } else { "Чаты" };
                if this != group {
                    group = this;
                    caption(ui, this);
                }
                self.chat_row(ui, chat, 0., &mut act);
            }
            let rest = Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.clip_rect().bottom());
            if let Some(chat) = dropped(ui, rest, "") {
                act = Some(Act::Move(chat, String::new()));
            }
        });
        follow(ui);
        if let Some(act) = act {
            self.act(ui.ctx(), act);
        }
    }

    fn projects(&self, ui: &mut Ui, rows: &[&ChatThread], act: &mut Option<Act>) {
        let area = caption(ui, "Проекты");
        if self.projects.is_empty() {
            let hint = "Чаты одного дела вместе: со своими указаниями и папкой";
            if row(ui, Line::new(icon::FOLDER_PLUS, "Новый проект")).on_hover_text(hint).clicked() {
                *act = Some(Act::Project(None));
            }
            return;
        }
        if corner(ui, Id::new("new project"), area, 0, icon::PLUS, true).on_hover_text("Новый проект").clicked() {
            *act = Some(Act::Project(None));
        }
        for project in &self.projects {
            let mine: Vec<_> = rows.iter().filter(|chat| chat.project == project.id).collect();
            let whole = ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 1.;
                let empty = self.page == Page::Chat && self.current.messages.is_empty();
                folder(ui, project, empty && self.current.project == project.id, act);
                let id = Id::new(("project", &project.id));
                let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, project.open);
                state.set_open(project.open);
                let openness = state.openness(ui.ctx());
                state.show_body_unindented(ui, |ui| {
                    ui.multiply_opacity(openness);
                    for chat in &mine {
                        self.chat_row(ui, chat, INDENT, act);
                    }
                    if mine.is_empty() {
                        let line = Line { indent: INDENT, faint: true, ..Line::new("", "Начать чат") };
                        if row(ui, line).clicked() {
                            *act = Some(Act::Start(project.id.clone()));
                        }
                    }
                });
            });
            if let Some(chat) = dropped(ui, whole.response.rect, &project.id) {
                *act = Some(Act::Move(chat, project.id.clone()));
            }
        }
    }

    fn chat_row(&self, ui: &mut Ui, chat: &ChatThread, indent: f32, act: &mut Option<Act>) {
        let area = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), ROW));
        let id = ui.id().with(&chat.id);
        let open = Popup::is_id_open(ui.ctx(), id);
        let show = ui.rect_contains_pointer(area) || open;
        let busy = !self.agent.idle() && self.agent.chat_id == chat.id;
        let note = if show { String::new() } else { ago(chat) };
        let selected = chat.id == self.current.id && self.page == Page::Chat;
        let response = row(ui, Line {
            note: &note,
            selected: selected || open,
            indent,
            keep: if show { 26. } else { 0. },
            drag: true,
            ..Line::new(if busy { icon::CIRCLE_NOTCH } else { "" }, &chat.title)
        });
        if response.clicked() {
            *act = Some(Act::Open(chat.id.clone()));
        }
        if response.drag_started() {
            response.dnd_set_drag_payload(Dragged {
                chat: chat.id.clone(),
                project: chat.project.clone(),
                title: chat.title.clone(),
            });
        }
        response.context_menu(|ui| menu(ui, chat, &self.projects, act));
        let more = corner(ui, id.with("more"), area, 0, icon::DOTS_THREE, show);
        Popup::menu(&more).id(id).show(|ui| menu(ui, chat, &self.projects, act));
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
            Act::Move(id, project) => self.file(&id, &project),
            Act::Start(project) => self.new_chat(&project),
            Act::Fold(id) => self.fold(&id),
            Act::Project(id) => self.draft_project(id.as_deref()),
            Act::Folder(id) => self.open_project_folder(&id),
            Act::Disband(id) => self.confirm_disband = Some(id),
        }
    }

    pub(super) fn change(&mut self, id: &str, change: impl FnOnce(&mut ChatThread)) {
        let mut chats = std::iter::once(&mut self.current).chain(&mut self.chats);
        let Some(chat) = chats.find(|c| c.id == id) else { return };
        change(chat);
        let result = self.store.save_chat(chat);
        self.report(|_| result);
    }

    pub(super) fn rename(&mut self, ctx: &egui::Context) {
        let Some((id, mut title)) = self.renaming.take() else { return };
        let mut done = None;
        let modal = theme::window(ctx, "rename", 340., |ui| {
            ui.label(theme::title("Название чата", 17.));
            let field = ui.add(
                egui::TextEdit::singleline(&mut title)
                    .char_limit(80)
                    .background_color(theme::c().side)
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
                if theme::second(ui, "Отмена").clicked() {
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
        let mut chats = std::iter::once(&self.current).chain(&self.chats);
        let title = chats.find(|c| c.id == id).map_or("", |c| &c.title);
        let about = format!("«{title}» удалится вместе с картинками. Вернуть его нельзя.");
        let Some(yes) = theme::sure(ctx, "Удалить чат?", &about, "Удалить") else { return };
        self.confirm_delete = None;
        if !yes {
            return;
        }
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
}

fn folder(ui: &mut Ui, project: &Project, here: bool, act: &mut Option<Act>) {
    let area = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), ROW));
    let id = Id::new(("folder", &project.id));
    let open = Popup::is_id_open(ui.ctx(), id);
    let show = ui.rect_contains_pointer(area) || open;
    let mark = if project.open { icon::FOLDER_OPEN } else { icon::FOLDER_SIMPLE };
    let keep = if show { 52. } else { 0. };
    let response = row(ui, Line { selected: open || here, keep, ..Line::new(mark, &project.name) });
    if response.clicked() {
        *act = Some(Act::Fold(project.id.clone()));
    }
    let mut options = |ui: &mut Ui| {
        ui.set_width(210.);
        ui.spacing_mut().item_spacing.y = 1.;
        let id = || project.id.clone();
        for (mark, name, choice) in [
            (icon::SLIDERS_HORIZONTAL, "Настроить", Act::Project(Some(id()))),
            (icon::FOLDER_OPEN, "Открыть папку", Act::Folder(id())),
        ] {
            if theme::item(ui, mark, name, "", false) {
                *act = Some(choice);
                ui.close();
            }
        }
        if theme::danger(ui, icon::TRASH, "Удалить проект") {
            *act = Some(Act::Disband(id()));
            ui.close();
        }
    };
    response.context_menu(&mut options);
    let more = corner(ui, id.with("more"), area, 0, icon::DOTS_THREE, show);
    Popup::menu(&more).id(id).show(&mut options);
    let plus = corner(ui, id.with("plus"), area, 1, icon::PLUS, show);
    if plus.on_hover_text("Новый чат в проекте").clicked() {
        *act = Some(Act::Start(project.id.clone()));
    }
}

fn corner(ui: &mut Ui, id: Id, area: Rect, place: usize, mark: &str, shown: bool) -> egui::Response {
    let center = area.right_center() - vec2(17. + 26. * place as f32, 0.);
    let response = ui.interact(Rect::from_center_size(center, vec2(24., 24.)), id, Sense::click());
    if shown {
        let heat = theme::heat(ui, response.id);
        let fill = theme::blend(egui::Color32::TRANSPARENT, theme::c().line, heat);
        ui.painter().rect_filled(response.rect, CornerRadius::same(6), fill);
        let color = theme::blend(theme::c().weak, theme::c().text, heat.min(1.));
        let font = egui::FontId::proportional(16.);
        ui.painter().text(center, egui::Align2::CENTER_CENTER, mark, font, color);
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, mark));
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn dropped(ui: &Ui, area: Rect, project: &str) -> Option<String> {
    let dragged = DragAndDrop::payload::<Dragged>(ui.ctx())?;
    if dragged.project == project || !ui.rect_contains_pointer(area) {
        return None;
    }
    let edge = Stroke::new(1.5_f32, theme::c().accent);
    ui.painter().rect_stroke(area, CornerRadius::same(8), edge, egui::StrokeKind::Inside);
    if !ui.input(|i| i.pointer.any_released()) {
        return None;
    }
    DragAndDrop::clear_payload(ui.ctx());
    Some(dragged.chat.clone())
}

fn follow(ui: &Ui) {
    let Some(dragged) = DragAndDrop::payload::<Dragged>(ui.ctx()) else { return };
    let Some(pointer) = ui.input(|i| i.pointer.hover_pos()) else { return };
    let layer = egui::LayerId::new(egui::Order::Tooltip, Id::new("dragged chat"));
    let paint = ui.ctx().layer_painter(layer);
    let text = crate::text::clip(&dragged.title, 32);
    let text = paint.layout_no_wrap(text, egui::FontId::proportional(14.), theme::c().text);
    let at = pointer + vec2(12., 8.);
    let area = Rect::from_min_size(at, text.size()).expand2(vec2(10., 6.));
    let edge = Stroke::new(1_f32, theme::c().line);
    paint.rect(area, CornerRadius::same(8), theme::c().raised, edge, egui::StrokeKind::Inside);
    paint.galley(at, text, theme::c().text);
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
}

const ROW: f32 = 32.;
const INDENT: f32 = 26.;

#[derive(Clone, Copy, Default)]
pub(super) struct Line<'a> {
    pub mark: &'a str,
    pub text: &'a str,
    pub note: &'a str,
    pub selected: bool,
    pub indent: f32,
    pub keep: f32,
    pub drag: bool,
    pub faint: bool,
}

impl<'a> Line<'a> {
    pub fn new(mark: &'a str, text: &'a str) -> Self {
        Self { mark, text, ..Self::default() }
    }
}

pub(super) fn row(ui: &mut Ui, line: Line) -> egui::Response {
    let sense = if line.drag { Sense::click_and_drag() } else { Sense::click() };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), sense);
    if ui.is_rect_visible(rect) {
        let c = theme::c();
        let heat = theme::heat(ui, response.id);
        let strength = if line.selected { 0.85 } else { 0.5 * heat };
        ui.painter().rect_filled(rect, CornerRadius::same(8), c.hover.gamma_multiply(strength.min(1.)));
        let center = |galley: &egui::Galley| rect.center().y - galley.size().y / 2.;
        let small = egui::FontId::proportional(12.);
        let note = ui.painter().layout_no_wrap(line.note.to_owned(), small, c.weak);
        let mut left = rect.left() + 10. + line.indent;
        if !line.mark.is_empty() {
            let font = egui::FontId::proportional(16.);
            let mark = ui.painter().layout_no_wrap(line.mark.to_owned(), font, c.weak);
            ui.painter().galley(pos2(left, center(&mark)), mark, c.weak);
            left += 26.;
        }
        let right = rect.right() - 10. - note.size().x.max(line.keep);
        let color = if line.faint { theme::blend(c.weak, c.text, heat.min(1.)) } else { c.text };
        let galley = egui::WidgetText::from(RichText::new(line.text).size(14.).color(color)).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            (right - left - 8.).max(0.),
            egui::TextStyle::Body,
        );
        ui.painter().galley(pos2(left, center(&galley)), galley, color);
        ui.painter().galley(pos2(rect.right() - 10. - note.size().x, center(&note)), note, c.weak);
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, line.text));
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}
