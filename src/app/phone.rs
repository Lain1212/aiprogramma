use super::{App, Kind, settings::section, theme};
use crate::{
    phone::{Ears, Hearing, Phone},
    platform,
};
use egui::{Color32, CornerRadius, Rect, RichText, Sense, Ui, emath::GuiRounding, vec2};
use egui_phosphor::regular as icon;
use qrcode::{Color, EcLevel, QrCode};

const QR: f32 = 240.;
const APK: &str = "https://github.com/Lain1212/aiprogramma/releases/latest/download/LocalPC-Agent.apk";

impl App {
    pub(super) fn tune_phone(&mut self) {
        let on = self.desk.settings.phone;
        platform::stay_awake(on);
        let result = self.phone.as_mut().map_or(Ok(()), |phone| phone.turn(on));
        if result.is_err() {
            self.desk.settings.phone = false;
        }
        self.report(|_| result);
    }

    pub(super) fn serve_phone(&mut self, ctx: &egui::Context) {
        let wants_voice = self.phone.as_mut().is_some_and(|phone| phone.serve(&mut self.desk));
        if wants_voice && !self.talk.installed && self.job.is_none() {
            self.install_voice(ctx);
        }
    }

    pub(super) fn show_phone(&mut self, ctx: &egui::Context) {
        let loading = self.job.as_ref().filter(|job| job.kind == Kind::Voice);
        let state = match loading {
            Some(_) => Ears::Loading,
            None if self.talk.installed => Ears::Ready,
            None => Ears::Missing,
        };
        let hearing = Hearing { state, part: loading.map(|job| job.part.unwrap_or(0.)) };
        let again = self.phone.as_mut().and_then(|phone| phone.show(&self.desk, &hearing));
        if let Some(wait) = again {
            ctx.request_repaint_after(wait);
        }
    }

    pub(super) fn phone_tab(&mut self, ui: &mut Ui) {
        section(ui, "Управлять с телефона", "Пишите помощнику с дивана: думает и работает этот компьютер, а телефон показывает те же чаты.", |ui| {
            theme::switch(ui, &mut self.desk.settings.phone, "Пускать телефон по Wi-Fi", "Только привязанные телефоны и только в домашней сети. Компьютер не заснёт, пока это включено. Если Windows спросит про доступ к сети, нажмите «Разрешить»");
        });
        let link = self.phone.as_mut().and_then(Phone::invite);
        if let Some(link) = link {
            section(ui, "Привязать телефон", "", |ui| self.pairing(ui, &link));
        }
        self.phones(ui);
    }

    fn pairing(&mut self, ui: &mut Ui, link: &str) {
        ui.horizontal(|ui| {
            code(ui, link);
            ui.add_space(14.);
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 10.;
                ui.add_space(4.);
                ui.label("1. Установите приложение на Android");
                ui.horizontal(|ui| {
                    if theme::second(ui, format!("{}  Ссылка на приложение", icon::COPY)).clicked() {
                        ui.ctx().copy_text(APK.to_owned());
                        self.notice = Some("Ссылка скопирована. Отправьте её себе и откройте на телефоне".into());
                    }
                });
                ui.label("2. Подключите телефон к тому же Wi-Fi");
                ui.label("3. Откройте приложение и наведите камеру на этот код");
                ui.label(theme::weak("Код одноразовый. После привязки телефон находит компьютер сам."));
            });
        });
        ui.add_space(6.);
        theme::unfold(ui, "phone help", false, |ui| theme::caption(ui, theme::weak("Телефон не видит компьютер?")), |ui| {
            ui.label(theme::weak("Проверьте, что оба в одной сети, а VPN на телефоне выключен. Если не помогло, соединение не пускает брандмауэр Windows."));
            let busy = self.job.as_ref().is_some_and(|job| job.kind == Kind::Door);
            if busy {
                theme::busy(ui);
            } else if theme::second(ui, format!("{}  Разрешить в брандмауэре", icon::SHIELD_CHECK)).clicked() {
                self.notice = None;
                self.spawn(ui.ctx(), Kind::Door, |_, _| platform::open_door().map(|()| None));
            }
        });
    }

    fn phones(&mut self, ui: &mut Ui) {
        let devices = self.phone.as_ref().map(Phone::devices).unwrap_or_default();
        if devices.is_empty() {
            return;
        }
        let mut gone = None;
        section(ui, "Привязанные телефоны", "", |ui| {
            for device in &devices {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(icon::DEVICE_MOBILE).size(18.).color(theme::c().weak));
                    ui.label(&device.name);
                    let seen = device.seen.unwrap_or(device.since).with_timezone(&chrono::Local);
                    ui.label(theme::weak(format!("был на связи {}", seen.format("%d.%m в %H:%M"))));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::quiet(ui, "Отвязать", "Телефон сразу потеряет доступ").clicked() {
                            gone = Some(device.id.clone());
                        }
                    });
                });
            }
        });
        if let Some(id) = gone {
            self.report(|app| app.phone.as_ref().map_or(Ok(()), |phone| phone.forget(&id)));
        }
    }
}

/// Код всегда чёрный на белом и с широким полем: так его видит любая камера.
fn code(ui: &mut Ui, link: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(QR, QR), Sense::hover());
    let paint = ui.painter();
    paint.rect_filled(rect, CornerRadius::same(14), Color32::WHITE);
    let Ok(code) = QrCode::with_error_correction_level(link, EcLevel::L) else { return };
    let pixels = ui.ctx().pixels_per_point();
    let inside = rect.shrink(QR * 0.09);
    let edge = |part: usize| inside.width() * part as f32 / code.width() as f32;
    for (index, color) in code.to_colors().into_iter().enumerate() {
        if color == Color::Dark {
            let (column, row) = (index % code.width(), index / code.width());
            let corner = |x, y| (inside.min + vec2(edge(x), edge(y))).round_to_pixels(pixels);
            let square = Rect::from_min_max(corner(column, row), corner(column + 1, row + 1));
            paint.rect_filled(square, 0., Color32::BLACK);
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use std::time::{Duration, Instant};
    use winit::{
        application::ApplicationHandler,
        event::WindowEvent,
        event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
        platform::windows::EventLoopBuilderExtWindows,
        window::{Window, WindowId},
    };

    struct Small {
        window: Option<Window>,
        since: Instant,
        frames: usize,
    }

    impl ApplicationHandler for Small {
        fn resumed(&mut self, events: &ActiveEventLoop) {
            let window = events.create_window(Window::default_attributes()).unwrap();
            window.set_minimized(true);
            self.window = Some(window);
        }

        fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
            let hidden = self.window.as_ref().is_some_and(|w| w.is_minimized() == Some(true));
            let settled = self.since.elapsed() > Duration::from_secs(1);
            if hidden && settled && matches!(event, WindowEvent::RedrawRequested) {
                self.frames += 1;
            }
        }

        fn about_to_wait(&mut self, events: &ActiveEventLoop) {
            if self.since.elapsed() > Duration::from_secs(4) {
                events.exit();
            }
            self.window.as_ref().unwrap().request_redraw();
            events.set_control_flow(ControlFlow::wait_duration(Duration::from_millis(50)));
        }
    }

    /// Телефон слушают на кадрах, поэтому свёрнутое окно тоже должно их получать.
    #[test]
    #[ignore = "Нужен рабочий стол"]
    fn native_minimised_window_gets_frames() {
        let events = EventLoop::builder().with_any_thread(true).build().unwrap();
        let mut small = Small { window: None, since: Instant::now(), frames: 0 };
        events.run_app(&mut small).unwrap();
        println!("ИТОГ кадров в свёрнутом окне за 3 секунды: {}", small.frames);
        assert!(small.frames > 20);
    }
}
