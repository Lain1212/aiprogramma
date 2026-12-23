use super::{App, Tab, settings::section, theme};
use crate::{
    hub::{Hub, Kind, key_name},
    storage::{Timbre, VoiceKey},
    voice::{self, Stage},
};
use egui::{Align, Layout, RichText, Sense, Ui, vec2};
use egui_phosphor::regular as icon;

const BARS: usize = 48;

impl App {
    pub(super) fn listening(&mut self, hub: &mut Hub, ui: &mut Ui) -> bool {
        let stage = hub.talk.stage();
        if stage == Stage::Idle {
            self.levels.clear();
            return false;
        }
        if stage == Stage::Listening {
            self.levels.push_back(hub.talk.level());
            if self.levels.len() > BARS {
                self.levels.pop_front();
            }
        }
        ui.horizontal(|ui| {
            let text = if stage == Stage::Listening { "Слушаю" } else { "Разбираю слова" };
            ui.label(RichText::new(text).size(15.));
            ui.add_space(8.);
            let (rect, _) = ui.allocate_exact_size(vec2(BARS as f32 * 6., 34.), Sense::hover());
            let missing = BARS - self.levels.len();
            for (i, level) in self.levels.iter().enumerate() {
                let x = rect.left() + (missing + i) as f32 * 6. + 2.;
                let height = 3. + level * 29.;
                let bar = egui::Rect::from_center_size(egui::pos2(x, rect.center().y), vec2(3., height));
                let fresh = (missing + i) as f32 / BARS as f32;
                ui.painter().rect_filled(bar, 2., theme::c().accent.gamma_multiply(0.25 + 0.75 * fresh));
            }
            if stage == Stage::Recognising {
                theme::busy(ui);
            }
        });
        ui.label(theme::weak("Помолчите секунду или нажмите ещё раз, и я начну. Esc отменит."));
        true
    }

    pub(super) fn microphone(&mut self, hub: &mut Hub, ui: &mut Ui) {
        let hint = match key_name(hub.desk.settings.voice.key) {
            _ if !hub.talk.installed => "Говорить голосом. Нужно один раз скачать модели".to_owned(),
            Some(name) => format!("Сказать голосом ({name} из любой программы)"),
            None => "Сказать голосом".to_owned(),
        };
        if hub.talk.speaking() {
            let mark = RichText::new(icon::SPEAKER_SLASH).size(18.);
            if theme::quiet(ui, mark, "Замолчать (Esc)").clicked() {
                hub.talk.quiet();
            }
        } else if theme::quiet(ui, RichText::new(icon::MICROPHONE).size(18.), &hint).clicked() {
            hub.talk_button();
        }
    }

    pub(super) fn attention(&mut self, hub: &mut Hub, ui: &mut Ui) {
        let voice = &hub.desk.settings.voice;
        if !hub.talk.installed || !voice.by_name || voice.name.trim().is_empty() {
            return;
        }
        let text = RichText::new(format!("{}  {}", icon::EAR, voice.name.trim())).size(13.);
        let hint = "Микрофон включён: помощник ждёт своё имя. Звук остаётся на компьютере и не сохраняется";
        if theme::quiet(ui, text, hint).clicked() {
            self.open_settings(hub);
            self.tab = Tab::Voice;
        }
    }

    pub(super) fn voice_tab(&mut self, hub: &mut Hub, ui: &mut Ui) {
        if !hub.talk.installed {
            return section(ui, "Говорить вместо того, чтобы печатать", "Нажали клавишу, сказали задачу, помощник сделал и ответил вслух. Распознаёт и говорит на этом компьютере, без интернета.", |ui| self.voice_card(hub, ui));
        }
        section(ui, "Клавиша", "Работает из любой программы. Нажмите и говорите, конец фразы помощник поймёт сам.", |ui| {
            theme::pills(ui, &mut hub.desk.settings.voice.key, &[
                (VoiceKey::F9, "F9"),
                (VoiceKey::Pause, "Pause"),
                (VoiceKey::CtrlAltJ, "Ctrl+Alt+J"),
                (VoiceKey::Off, "Без клавиши"),
            ]);
        });
        section(ui, "Отзываться на имя", "", |ui| {
            let voice = &mut hub.desk.settings.voice;
            theme::switch(ui, &mut voice.by_name, "Ждать, пока позовут", "«Джарвис, открой блокнот» сработает без клавиш. Микрофон при этом включён всё время. Звук не покидает компьютер и не сохраняется");
            if voice.by_name {
                ui.horizontal(|ui| {
                    ui.label("Имя");
                    let edit = egui::TextEdit::singleline(&mut voice.name).desired_width(180.).char_limit(24);
                    ui.add(edit.margin(egui::Margin::symmetric(10, 6)));
                });
            }
        });
        section(ui, "Ответ", "", |ui| {
            theme::switch(ui, &mut hub.desk.settings.voice.aloud, "Отвечать вслух", "Когда задача сказана голосом. На вопросы помощника можно ответить «да», «нет» или «да, на всё»");
            ui.add_space(4.);
            ui.horizontal(|ui| {
                let timbres = [(Timbre::Man, "Мужской голос"), (Timbre::Woman, "Женский голос")];
                theme::pills(ui, &mut hub.desk.settings.voice.timbre, &timbres);
                let speaking = hub.talk.speaking();
                let (mark, name) = if speaking { (icon::STOP, "Хватит") } else { (icon::PLAY, "Послушать") };
                if theme::quiet(ui, format!("{mark}  {name}"), "").clicked() {
                    if speaking {
                        hub.talk.quiet();
                    } else {
                        hub.try_voice();
                    }
                }
            });
        });
        ui.add_space(14.);
        ui.label(theme::weak("Микрофон и колонки берутся те, что выбраны в Windows. Видеопамять голос не занимает. Опасное действие нужно подтвердить словом «разрешаю»."));
    }

    fn voice_card(&mut self, hub: &mut Hub, ui: &mut Ui) {
        theme::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            let Some(job) = hub.jobs.get(Kind::Voice) else {
                ui.label("Слух и голос от Сбера: GigaAM и GigaEdge");
                ui.label(theme::weak(format!("Скачается {} МБ, один раз. Настраивать ничего не нужно.", voice::megabytes())));
                ui.add_space(4.);
                if theme::primary(ui, "Скачать голос").clicked() {
                    hub.install_voice();
                }
                return;
            };
            ui.label("Скачиваю голос");
            theme::progress(ui, "voice", job.part(), f32::INFINITY);
            ui.horizontal(|ui| {
                ui.label(theme::weak(job.label()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if theme::quiet(ui, "Отменить", "").clicked() {
                        job.stop();
                    }
                });
            });
        });
    }

    #[cfg(all(test, feature = "preview"))]
    pub(super) fn preview_listening(&mut self, hub: &mut Hub) {
        hub.talk.preview();
        let wave = |i: usize| ((i as f32 * 0.55).sin() * (i as f32 * 0.13).cos()).abs();
        self.levels = (0..BARS).map(wave).collect();
    }
}
