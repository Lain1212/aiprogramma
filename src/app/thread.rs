use super::{
    App,
    goal::RESUME,
    steps::{ask, helpers},
    theme,
};
use crate::{
    agent::{Decision, Stage},
    desk::{
        offers::TEACH,
        story::{self, pace},
    },
    hub::Hub,
    storage::{ChatMessage, Role},
};
use egui::{
    Align, CornerRadius, Frame, Layout, Margin, RichText, ScrollArea, Sense, Stroke, Ui, vec2,
};
use egui_phosphor::regular as icon;

#[derive(Default)]
pub(super) struct Arrival {
    chat: String,
    from: usize,
    count: usize,
    at: f64,
}

impl Arrival {
    fn note(&mut self, chat: &str, count: usize, now: f64) {
        if self.chat != chat {
            *self = Self { chat: chat.to_owned(), from: count, count, at: now };
        } else if count > self.count {
            (self.from, self.at) = (self.count, now);
        }
        self.count = count;
    }

    fn opacity(&self, index: usize, now: f64) -> f32 {
        let part = ((now - self.at) / 0.2) as f32;
        if index < self.from { 1. } else { part.clamp(0.1, 1.) }
    }
}

pub(super) enum Act {
    Retry,
    Resume,
    Edit(usize),
    Thinking(bool),
    Decide(Decision),
    Read(usize),
    Undo(String),
    Teach,
}

impl App {
    pub(super) fn chat_page(&mut self, hub: &mut Hub, ctx: &egui::Context) {
        self.refresh(hub);
        if !hub.desk.current.messages.is_empty() {
            self.composer(hub, ctx);
        }
        egui::CentralPanel::default().frame(Frame::new().fill(theme::c().back)).show(ctx, |ui| {
            self.appear(hub, ui);
            if hub.desk.current.messages.is_empty() {
                self.welcome(hub, ui);
            } else {
                self.messages(hub, ui);
            }
        });
    }

    fn messages(&mut self, hub: &mut Hub, ui: &mut Ui) {
        let mut act = None;
        let id = hub.desk.current.id.clone();
        let down = std::mem::take(&mut self.to_bottom);
        self.arrival.note(&id, hub.desk.current.messages.len(), ui.input(|i| i.time));
        let area = ScrollArea::vertical()
            .id_salt(&id)
            .auto_shrink(false)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                ui.add_space(18.);
                theme::column(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.;
                    self.conversation(hub, ui, &mut act);
                    if hub.desk.working_here() {
                        self.activity(hub, ui, &mut act);
                    }
                });
                ui.add_space(24.);
                if down {
                    ui.scroll_to_cursor(Some(Align::BOTTOM));
                }
            });
        let below = area.content_size.y - area.state.offset.y - area.inner_rect.height();
        let arrow = ui.id().with("down");
        let shown = ui.ctx().animate_bool_with_time(arrow.with("shown"), below > 240., 0.15);
        if shown > 0. {
            let at = area.inner_rect.center_bottom() - vec2(0., 26. - 8. * (1. - shown));
            let rect = egui::Rect::from_center_size(at, vec2(34., 34.));
            let response = ui.interact(rect, arrow, Sense::click());
            let fill = theme::blend(theme::c().raised, theme::c().hover, theme::heat(ui, arrow).min(1.));
            let mut paint = ui.painter().clone();
            paint.multiply_opacity(shown);
            paint.circle(at, 17., fill, Stroke::new(1_f32, theme::c().line));
            let font = egui::FontId::proportional(16.);
            paint.text(at, egui::Align2::CENTER_CENTER, icon::ARROW_DOWN, font, theme::c().text);
            if response.on_hover_text("К последнему сообщению").clicked() {
                self.to_bottom = true;
                ui.ctx().request_repaint();
            }
        }
        match act {
            Some(Act::Retry) => hub.report(|hub| {
                let id = hub.desk.current.id.clone();
                hub.desk.retry(&id)
            }),
            Some(Act::Resume) => hub.report(|hub| hub.desk.resume(&id)),
            Some(Act::Edit(index)) => hub.edit(index),
            Some(Act::Read(index)) => hub.read_message(index),
            Some(Act::Thinking(open)) => hub.desk.settings.show_thinking = open,
            Some(Act::Decide(decision)) => hub.desk.decide(decision),
            Some(Act::Undo(task)) => hub.report(|hub| hub.desk.undo(&id, &task)),
            Some(Act::Teach) => {
                hub.report(|hub| hub.desk.send(&id, ChatMessage::new(Role::User, TEACH)));
            }
            None => (),
        }
    }

    pub(super) fn sized(&mut self, hub: &Hub, ui: &mut Ui, index: usize, count: usize, act: &mut Option<Act>) {
        let width = ui.available_width();
        let top = ui.cursor().top();
        if index + 2 < count
            && let Some((w, h)) = self.cache.heights.get(&index)
            && *w == width
        {
            let clip = ui.clip_rect();
            if top + h < clip.top() - 300. || top > clip.bottom() + 300. {
                ui.allocate_space(vec2(width, *h));
                return;
            }
        }
        let opacity = self.arrival.opacity(index, ui.input(|i| i.time));
        let response = ui.scope(|ui| {
            if opacity < 1. {
                ui.multiply_opacity(opacity);
                ui.ctx().request_repaint();
            }
            ui.push_id(index, |ui| self.message(hub, ui, index, count, act));
        });
        self.cache.heights.insert(index, (width, response.response.rect.height()));
    }

    fn message(&mut self, hub: &Hub, ui: &mut Ui, index: usize, count: usize, act: &mut Option<Act>) {
        let message = &hub.desk.current.messages[index];
        match message.role {
            Role::User => self.user(hub, ui, index, act),
            Role::Assistant => {
                let live = index + 1 == count && hub.desk.working_here();
                self.assistant(hub, ui, index, index + 1 == count, live, act)
            }
            Role::Tool => self.tool(hub, ui, index),
            Role::System => (),
        }
    }

    fn user(&mut self, hub: &Hub, ui: &mut Ui, index: usize, act: &mut Option<Act>) {
        let images = hub.desk.current.messages[index].images.clone();
        ui.add_space(14.);
        let top = ui.cursor().top();
        ui.with_layout(Layout::top_down(Align::Max), |ui| {
            for name in &images {
                self.picture(hub, ui, name, vec2(320., 220.));
            }
            let message = &hub.desk.current.messages[index];
            if message.planned.is_some() {
                ui.label(theme::weak(format!("{}  По расписанию", icon::CLOCK)).size(12.5));
            }
            let text = &message.content;
            if !text.is_empty() {
                let galley = egui::WidgetText::from(text.as_str()).into_galley(
                    ui,
                    Some(egui::TextWrapMode::Wrap),
                    ui.available_width() * 0.8 - 28.,
                    egui::TextStyle::Body,
                );
                Frame::new()
                    .fill(theme::c().raised)
                    .corner_radius(CornerRadius::same(18))
                    .inner_margin(Margin::symmetric(14, 9))
                    .show(ui, |ui| ui.label(galley));
            }
            let row = egui::Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 28.));
            let zone = ui.max_rect().with_min_y(top).with_max_y(row.bottom());
            let layout = Layout::right_to_left(Align::Center);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.), layout, |ui| {
                ui.set_min_height(28.);
                let over = ui.rect_contains_pointer(zone);
                let shown = ui.ctx().animate_bool_with_time(ui.id().with("actions"), over, 0.12);
                if shown == 0. {
                    return;
                }
                ui.multiply_opacity(shown);
                ui.spacing_mut().item_spacing.x = 0.;
                if hub.desk.agent.idle() && theme::quiet(ui, icon::PENCIL_SIMPLE, "Изменить").clicked() {
                    *act = Some(Act::Edit(index));
                }
                let text = &hub.desk.current.messages[index].content;
                if !text.is_empty() && theme::copy(ui, "Скопировать") {
                    ui.ctx().copy_text(text.clone());
                }
            });
        });
    }

    fn assistant(
        &mut self, hub: &Hub,
        ui: &mut Ui,
        index: usize,
        last: bool,
        live: bool,
        act: &mut Option<Act>,
    ) {
        let message = &hub.desk.current.messages[index];
        let acting = story::acting(message, live, &hub.desk.agent.state);
        let aside = acting && message.content.chars().count() < story::ASIDE;
        let plan = if aside { message.content.trim() } else { "" };
        if !message.thinking.is_empty() || !plan.is_empty() {
            let busy = live && message.content.is_empty() && !acting;
            let open = last && hub.desk.settings.show_thinking;
            if let Some(open) = thoughts(ui, message, plan, busy, open) {
                *act = Some(Act::Thinking(open));
            }
        }
        if !message.content.is_empty() && !aside {
            super::markdown::show(ui, &message.content);
        }
        if let Some(notice) = &message.notice {
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::INFO).color(theme::c().warn));
                ui.label(theme::weak(notice));
            });
        }
        if !live && message.calls.is_empty() && (!message.content.is_empty() || last) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.;
                ui.add_space(-8.);
                if !message.content.is_empty() && theme::copy(ui, "Скопировать") {
                    ui.ctx().copy_text(message.content.clone());
                }
                if !message.content.is_empty()
                    && hub.talk.installed
                    && theme::quiet(ui, icon::SPEAKER_HIGH, "Прочитать вслух").clicked()
                {
                    *act = Some(Act::Read(index));
                }
                if last
                    && hub.desk.agent.idle()
                    && theme::quiet(ui, icon::ARROW_CLOCKWISE, "Ответить заново").clicked()
                {
                    *act = Some(Act::Retry);
                }
                if last
                    && hub.desk.agent.idle()
                    && story::resumable(&hub.desk, &hub.desk.current)
                    && theme::quiet(ui, format!("{}  Продолжить", icon::PLAY), RESUME).clicked()
                {
                    *act = Some(Act::Resume);
                }
                if hub.desk.settings.stats && message.took > 0. {
                    ui.add_space(6.);
                    let took = if self.worked(hub, index) { 0. } else { message.took };
                    ui.label(theme::weak(pace(took, message.speed)).size(12.5))
                        .on_hover_text("Сколько заняла вся задача и как быстро писался ответ");
                }
            });
        }
    }

    pub(super) fn picture(&mut self, hub: &Hub, ui: &mut Ui, name: &str, max: egui::Vec2) {
        if !self.cache.pictures.contains_key(name) {
            let decoded = hub.desk
                .store
                .image_path(name)
                .and_then(|p| std::fs::read(p).ok())
                .and_then(|bytes| image::load_from_memory(&bytes).ok());
            let Some(decoded) = decoded else {
                ui.label(theme::weak("Картинка не найдена"));
                return;
            };
            let rgba = decoded.thumbnail(1120, 1120).to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            let pixels = egui::ColorImage::from_rgba_unmultiplied(size, &rgba);
            let texture = ui.ctx().load_texture(name, pixels, egui::TextureOptions::LINEAR);
            self.cache.pictures.insert(name.to_owned(), texture);
        }
        let mut opened = false;
        if let Some(texture) = self.cache.pictures.get(name) {
            let image = egui::Image::new(texture)
                .fit_to_exact_size(fit(texture.size_vec2(), max))
                .corner_radius(CornerRadius::same(10));
            let shown = ui.add(image.sense(Sense::click()));
            opened = shown.on_hover_cursor(egui::CursorIcon::ZoomIn).clicked();
        }
        if opened {
            self.view_picture(hub, ui.ctx(), name);
        }
    }

    fn activity(&mut self, hub: &Hub, ui: &mut Ui, act: &mut Option<Act>) {
        if let Some(question) = hub.desk.asking() {
            return ask(ui, question, act);
        }
        let Some(text) = story::activity(&hub.desk) else { return };
        ui.add_space(4.);
        let crew = hub.desk.agent.helpers();
        if !crew.is_empty() {
            helpers(ui, crew);
            if crew.iter().any(|helper| helper.stage == Stage::Working) {
                return;
            }
            ui.add_space(4.);
        }
        ui.horizontal(|ui| {
            theme::busy(ui);
            ui.label(theme::weak(text));
        });
        if hub.desk.agent.shortcut() {
            ui.label(theme::weak("Ctrl+Alt+F8 остановит управление из любой программы").size(12.));
        }
    }
}

fn fit(size: egui::Vec2, max: egui::Vec2) -> egui::Vec2 {
    size * (max.x / size.x).min(max.y / size.y).min(1.)
}

fn thoughts(
    ui: &mut Ui,
    message: &ChatMessage,
    plan: &str,
    busy: bool,
    open: bool,
) -> Option<bool> {
    let title = story::thoughts(message, busy);
    let header = |ui: &mut Ui| {
        theme::caption(ui, RichText::new(icon::BRAIN).color(theme::c().weak).size(15.));
        theme::caption(ui, theme::weak(title).size(14.));
        if busy {
            theme::busy(ui);
        }
    };
    theme::unfold(ui, "thoughts", open, header, |ui| {
        let response = ui.horizontal(|ui| {
            ui.add_space(12.);
            ui.vertical(|ui| {
                for text in [message.thinking.trim(), plan] {
                    if !text.is_empty() {
                        super::markdown::show_quiet(ui, text);
                    }
                }
            });
        });
        let rect = response.response.rect;
        let line = egui::Rect::from_min_size(rect.min + vec2(6., 0.), vec2(2., rect.height()));
        ui.painter().rect_filled(line, CornerRadius::same(1), theme::c().line);
        ui.add_space(6.);
    })
}

