use super::{App, settings::section, theme};
use crate::{
    hub::{Hub, Kind},
    phone::{Phone, Reach},
};
use egui::{Color32, CornerRadius, Margin, Rect, RichText, Sense, Ui, emath::GuiRounding, vec2};
use egui_phosphor::regular as icon;
use qrcode::{Color, EcLevel, QrCode};

const QR: f32 = 240.;
const APK: &str = "https://github.com/Lain1212/aiprogramma/releases/latest/download/LocalPC-Agent.apk";

impl App {
    pub(super) fn phone_tab(&mut self, hub: &mut Hub, ui: &mut Ui) {
        section(ui, "Управлять с телефона", "Пишите помощнику с дивана: думает и работает этот компьютер, а телефон показывает те же чаты.", |ui| {
            theme::switch(ui, &mut hub.desk.settings.phone, "Пускать телефон по Wi-Fi", "Только привязанные телефоны и только в домашней сети. Компьютер не заснёт, пока это включено. Если Windows спросит про доступ к сети, нажмите «Разрешить»");
            if hub.desk.settings.phone {
                theme::switch(ui, &mut hub.desk.settings.away, "Пускать и не из дома", "Через интернет, пока приложение на телефоне открыто и вход подтверждён отпечатком или ПИН. Разрешить нужно ещё и на самом телефоне: дома он спросит сам");
                if hub.desk.settings.away {
                    self.outside(hub, ui);
                }
            }
        });
        let link = hub.phone.as_mut().and_then(Phone::invite);
        if let Some(link) = link {
            section(ui, "Привязать телефон", "", |ui| self.pairing(hub, ui, &link));
        }
        self.phones(hub, ui);
    }

    fn outside(&mut self, hub: &mut Hub, ui: &mut Ui) {
        let reach = hub.phone.as_ref().map(Phone::reach).unwrap_or_default();
        ui.horizontal(|ui| {
            match reach {
                Reach::Closed | Reach::Opening => theme::busy(ui),
                Reach::Open(_) => theme::dot(ui, theme::c().good),
                Reach::Stuck(_) => theme::dot(ui, theme::c().bad),
            }
            ui.add(egui::Label::new(theme::weak(reach.words())).wrap());
        });
        theme::unfold(ui, "relay", false, |ui| theme::caption(ui, theme::weak("Через кого идёт связь?")), |ui| {
            ui.label(theme::weak("Телефон и компьютер находят друг друга через бесплатные серверы iroh. Серверы видят, что два устройства связаны, но не видят, о чём вы говорите. Иногда они могут быть медленными или не работать. Если есть свой сервер iroh-relay, впишите его адрес."));
            ui.horizontal(|ui| {
                let hint = RichText::new("https://relay.example.com").color(theme::c().weak);
                let field = egui::TextEdit::singleline(&mut self.relay).hint_text(hint);
                let width = (ui.available_width() - 130.).max(120.);
                let field = ui.add(field.desired_width(width).margin(Margin::symmetric(10, 8)));
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let news = self.relay.trim() != hub.desk.settings.relay;
                if news && (theme::second(ui, "Сохранить").clicked() || enter) {
                    hub.desk.settings.relay = self.relay.trim().to_owned();
                }
            });
        });
    }

    fn pairing(&mut self, hub: &mut Hub, ui: &mut Ui, link: &str) {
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
                        hub.notice = Some("Ссылка скопирована. Отправьте её себе и откройте на телефоне".into());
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
            if hub.jobs.get(Kind::Door).is_some() {
                theme::busy(ui);
            } else if theme::second(ui, format!("{}  Разрешить в брандмауэре", icon::SHIELD_CHECK)).clicked() {
                hub.open_door();
            }
        });
    }

    fn phones(&mut self, hub: &mut Hub, ui: &mut Ui) {
        let devices = hub.phone.as_ref().map(Phone::devices).unwrap_or_default();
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
            hub.report(|hub| hub.phone.as_ref().map_or(Ok(()), |phone| phone.forget(&id)));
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
