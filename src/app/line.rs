//! Окошко строки поверх любой программы.
use super::{markdown, steps::ask, theme, thread::Act};
use crate::{
    desk::story,
    front::{Front, Opened, Shape},
    hub::{self, Bell, Hub, Line, Shared},
    presence,
};
use egui::{
    Align, Context, Frame, Key, Layout, Margin, RichText, Stroke, Ui,
    ViewportBuilder, ViewportCommand, vec2,
};
use egui_phosphor::regular as icon;

const WIDTH: f32 = 640.;
const TALLEST: f32 = 380.;
const GAP: f32 = 8.;
const EDGE: i8 = 14;
const READY: [&str; 5] = ["Переведи", "Исправь ошибки", "Сократи", "Объясни", "Ответь на это"];

/// То, что окошко помнит между кадрами.
#[derive(Default)]
pub(super) struct Strip {
    /// Сколько кадров оно уже на экране.
    frames: u32,
    height: f32,
    /// На него уже смотрели: если теперь смотрят в другое место, пора уйти.
    looked: bool,
}

pub(super) fn builder() -> ViewportBuilder {
    ViewportBuilder::default()
        .with_title(presence::LINE)
        .with_inner_size([WIDTH, 60.])
        .with_decorations(false)
        .with_resizable(false)
        .with_taskbar(false)
        .with_always_on_top()
        .with_active(true)
}

impl Strip {
    pub(super) fn show(&mut self, hub: &mut Hub, ctx: &Context) {
        let Some(mut line) = hub.line.take() else { return };
        self.place(&line, ctx);
        let mut then = Then::Nothing;
        let frame = Frame::new()
            .fill(theme::c().raised)
            .stroke(Stroke::new(1_f32, theme::c().line))
            .inner_margin(Margin::same(EDGE));
        let height = egui::CentralPanel::default()
            .frame(frame)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = GAP;
                let top = ui.cursor().top();
                field(ui, &mut line, &mut then);
                hub.line = Some(line);
                body(ui, hub, &mut then);
                ui.cursor().top() - top - GAP + 2. * f32::from(EDGE) + 2.
            })
            .inner;
        if (height - self.height).abs() > 0.5 {
            self.height = height;
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(WIDTH, height)));
        }
        let focused = ctx.input(|i| i.focused);
        self.looked |= focused;
        let left = self.looked && !focused;
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            then = if hub.line_works() { Then::Stop } else { Then::Close };
        }
        match then {
            Then::Ask(text) => hub.ask_line(&text),
            Then::Decide(decision) => hub.decide_line(decision),
            Then::Paste => hub.paste_line(),
            Then::Expand => hub.expand_line(),
            Then::Stop => hub.stop_line(),
            Then::Close => hub.close_line(),
            // Пока ничего не спросили, строка не мешает: щёлкнули мимо, и её нет.
            Then::Nothing if left && hub.line.as_ref().is_some_and(|line| line.chat.is_none()) => {
                hub.close_line();
            }
            Then::Nothing => (),
        }
        if hub.line.is_none() {
            *self = Self::default();
        }
    }

    /// Ставит окошко в верхнюю треть того экрана, где работает человек. Размер точки известен
    /// только после появления, а на другом экране он может быть другим.
    fn place(&mut self, line: &Line, ctx: &Context) {
        self.frames += 1;
        if self.frames > 3 {
            return;
        }
        let [left, top, width, height] = line.grabbed.area.map(|side| side as f32);
        let point = ctx.pixels_per_point();
        if width > 0. {
            let at = egui::pos2(left + (width - WIDTH * point) / 2., top + height * 0.22) / point;
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(at));
        }
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        ctx.request_repaint();
        if self.frames == 1 {
            presence::round(presence::LINE);
        }
    }
}

enum Then {
    Nothing,
    Ask(String),
    Decide(crate::agent::Decision),
    Paste,
    Expand,
    Stop,
    Close,
}

fn field(ui: &mut Ui, line: &mut Line, then: &mut Then) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(icon::SPARKLE).size(18.).color(theme::c().accent));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if theme::quiet(ui, icon::ARROWS_OUT_SIMPLE, "Открыть в большом окне").clicked() {
                *then = Then::Expand;
            }
            let hint = match (&line.chat, line.grabbed.text.is_empty()) {
                (Some(_), _) => "Спросить ещё",
                (None, true) => "Спросите или скажите, что сделать",
                (None, false) => "Что сделать с выделенным?",
            };
            let edit = egui::TextEdit::singleline(&mut line.text)
                .frame(false)
                .desired_width(f32::INFINITY)
                .font(egui::FontId::proportional(17.))
                .hint_text(RichText::new(hint).color(theme::c().weak));
            let response = ui.add(edit);
            let enter = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if enter && !line.text.trim().is_empty() {
                *then = Then::Ask(line.text.clone());
            }
            if !response.has_focus() {
                response.request_focus();
            }
        });
    });
    if line.chat.is_some() {
        return;
    }
    if !line.grabbed.text.is_empty() {
        let about = line.grabbed.text.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut drop = false;
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                drop = theme::quiet(ui, icon::X, "Спросить без выделенного").clicked();
                let about = theme::weak(format!("{}  {about}", icon::QUOTES));
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(about).truncate());
                });
            });
        });
        if drop {
            line.grabbed.text.clear();
        } else if line.text.is_empty() {
            ui.horizontal_wrapped(|ui| {
                for ready in READY {
                    if theme::second(ui, ready).clicked() {
                        *then = Then::Ask(ready.to_owned());
                    }
                }
            });
        }
    }
    if let Some(trouble) = &line.trouble {
        ui.label(RichText::new(trouble).color(theme::c().bad));
    }
}

fn body(ui: &mut Ui, hub: &Hub, then: &mut Then) {
    let works = hub.line_works();
    if let Some(question) = hub.desk.asking().filter(|_| works) {
        let mut act = None;
        ask(ui, question, &mut act);
        if let Some(Act::Decide(decision)) = act {
            *then = Then::Decide(decision);
        }
        return;
    }
    if let Some(answer) = hub.line_answer() {
        if !answer.content.is_empty() {
            ui.separator();
            theme::scroll("answer", TALLEST).stick_to_bottom(works).show(ui, |ui| {
                ui.set_width(ui.available_width());
                markdown::show(ui, &answer.content);
            });
        }
        if let Some(notice) = &answer.notice {
            ui.label(theme::weak(notice));
        }
        if !works && !answer.content.is_empty() {
            let taken = hub.line.as_ref().is_some_and(|line| line.grabbed.window != 0);
            ui.horizontal(|ui| {
                if taken && theme::primary(ui, "Вставить").clicked() {
                    *then = Then::Paste;
                }
                if theme::second(ui, "Скопировать").clicked() {
                    ui.ctx().copy_text(answer.content.clone());
                    *then = Then::Close;
                }
            });
        }
    }
    if let Some(text) = story::activity(&hub.desk).filter(|_| works) {
        ui.horizontal(|ui| {
            theme::busy(ui);
            ui.label(theme::weak(text));
        });
    }
}

/// Показывает строку, когда большого окна нет, и возвращается, когда её убрали.
pub fn open_line(hub: &Shared, bell: &Bell, front: &Front) -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: builder(),
        #[cfg(all(test, windows))]
        event_loop_builder: super::anywhere(),
        ..Default::default()
    };
    eframe::run_native(
        presence::LINE,
        options,
        Box::new(|cc| {
            let ctx = &cc.egui_ctx;
            super::dress(ctx, &hub::lock(hub).desk.settings);
            let opened = front.open(Shape::Line, super::Shown(ctx.clone()));
            Ok(Box::new(Alone { strip: Strip::default(), hub: hub.clone(), bell: bell.clone(), _opened: opened }))
        }),
    )
}

struct Alone {
    strip: Strip,
    hub: Shared,
    bell: Bell,
    _opened: Opened,
}

impl eframe::App for Alone {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        let mut hub = hub::lock(&self.hub);
        self.strip.show(&mut hub, ctx);
        if hub.line.is_none() {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        drop(hub);
        self.bell.nudge();
    }
}
