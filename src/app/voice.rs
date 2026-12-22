use super::{
    App, Kind, Page, Tab,
    settings::section,
    theme,
};
use crate::{
    agent::{Decision, State},
    presence::{Hotkey, Keys},
    storage::{Role, Timbre, VoiceKey},
    voice::{self, News, Reader, Reply, Stage, Voice},
};
use egui::{Align, Layout, RichText, Sense, Ui, vec2};
use egui_phosphor::regular as icon;
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

const BARS: usize = 48;
const SAMPLE: &str = "Привет! Я слышу вас и отвечаю прямо с этого компьютера.";

pub(super) struct Talk {
    voice: Voice,
    key: Option<Hotkey>,
    pressed: Arc<AtomicBool>,
    pub installed: bool,
    aloud: Option<Aloud>,
    listen_next: bool,
    levels: VecDeque<f32>,
}

struct Aloud {
    chat: String,
    at: usize,
    reader: Reader,
    asked: bool,
}

impl Talk {
    pub fn new(ctx: &egui::Context, gentle: bool) -> Self {
        let dir = voice::folder();
        let ctx = ctx.clone();
        Self {
            installed: voice::installed(&dir),
            voice: Voice::new(dir, gentle, move || ctx.request_repaint()),
            key: None,
            pressed: Arc::default(),
            aloud: None,
            listen_next: false,
            levels: VecDeque::new(),
        }
    }

    pub fn ears(&self) -> impl Fn(&[i16]) -> anyhow::Result<String> + Send + Sync + 'static {
        self.voice.ears()
    }

    pub fn quiet(&mut self) {
        self.aloud = None;
        self.listen_next = false;
        self.voice.hush();
        self.voice.cancel();
    }

    pub fn busy(&self) -> bool {
        self.voice.stage() != Stage::Idle || self.voice.speaking()
    }

    pub fn listening(&self) -> bool {
        self.voice.stage() == Stage::Listening
    }

    pub fn speaking(&self) -> bool {
        self.voice.speaking()
    }

    pub fn read(&mut self, text: &str, voice: &'static str) {
        self.quiet();
        let mut reader = Reader::default();
        while let Some(line) = reader.next(text, true) {
            self.voice.say(line, voice);
        }
    }
}

fn voice_id(timbre: Timbre) -> &'static str {
    match timbre {
        Timbre::Woman => "voice_1",
        Timbre::Man => "voice_2",
    }
}

fn keys(key: VoiceKey) -> Option<(Keys, &'static str)> {
    Some(match key {
        VoiceKey::F9 => (Keys::F9, "F9"),
        VoiceKey::Pause => (Keys::PAUSE, "Pause"),
        VoiceKey::CtrlAltJ => (Keys::CTRL_ALT_J, "Ctrl+Alt+J"),
        VoiceKey::Off => return None,
    })
}

impl App {
    fn timbre(&self) -> &'static str {
        voice_id(self.desk.settings.voice.timbre)
    }

    pub(super) fn tune_voice(&mut self, ctx: &egui::Context) {
        self.talk.key = None;
        if !self.talk.installed {
            return;
        }
        let voice = &self.desk.settings.voice;
        if let Some((keys, name)) = keys(voice.key) {
            let (pressed, ctx) = (self.talk.pressed.clone(), ctx.clone());
            self.talk.key = Hotkey::register(keys, move || {
                pressed.store(true, Ordering::Release);
                ctx.request_repaint();
            });
            if self.talk.key.is_none() {
                self.notice = Some(format!("{name} уже занята другой программой. Клавишу для голоса можно сменить в настройках"));
            }
        }
        let name = voice.name.trim().to_owned();
        self.talk.voice.answer_to((voice.by_name && !name.is_empty()).then_some(name));
    }

    pub(super) fn talk_button(&mut self) {
        if !self.talk.installed {
            self.open_settings();
            self.tab = Tab::Voice;
            return;
        }
        match self.talk.voice.stage() {
            Stage::Listening => self.talk.voice.finish(),
            Stage::Recognising => (),
            Stage::Idle => {
                self.talk.quiet();
                self.listen_to_voice();
            }
        }
    }

    fn listen_to_voice(&mut self) {
        self.desk.start_model();
        self.talk.levels.clear();
        self.talk.voice.listen();
    }

    fn follow(&mut self) {
        if self.desk.settings.voice.aloud && self.talk.aloud.is_none() {
            let (chat, at) = (self.desk.current.id.clone(), self.desk.current.messages.len());
            let reader = Reader::default();
            self.talk.aloud = Some(Aloud { chat, at, reader, asked: false });
        }
    }

    pub(super) fn converse(&mut self) {
        if self.talk.pressed.swap(false, Ordering::AcqRel) {
            self.talk_button();
        }
        while let Some(news) = self.talk.voice.poll() {
            match news {
                News::Heard(text) => self.heard(text),
                News::Said if std::mem::take(&mut self.talk.listen_next) => self.listen_to_voice(),
                News::Silence if self.desk.working_here() => self.follow(),
                News::Said | News::Silence => (),
                News::Failed(why) => {
                    self.talk.aloud = None;
                    self.notice = Some(why);
                }
            }
        }
        self.read_aloud();
    }

    fn heard(&mut self, text: String) {
        if let State::Asking(question) = &self.desk.agent.state
            && let Some(reply) = voice::reply(&text)
        {
            let danger = question.danger.is_some();
            let decision = match reply {
                Reply::No => Decision::Deny,
                _ if danger && !voice::firm(&text) => {
                    self.talk.voice.say("Это опасное действие. Скажите «разрешаю» или «нет».", self.timbre());
                    self.talk.voice.over();
                    self.talk.listen_next = true;
                    return;
                }
                Reply::Always if !danger => Decision::More,
                Reply::Always | Reply::Yes => Decision::Once,
            };
            if self.desk.working_here() {
                self.follow();
            }
            self.desk.decide(decision);
            return;
        }
        if voice::stop(&text) {
            self.talk.quiet();
            if !self.desk.agent.idle() {
                self.halt("Остановлено голосом");
            }
            return;
        }
        if !self.desk.agent.idle() && !self.desk.working_here() {
            return self.talk.voice.say("Я ещё занят в другом чате.", self.timbre());
        }
        self.cancel_edit();
        self.page = Page::Chat;
        let aloud = self.desk.settings.voice.aloud;
        if !self.submit(text, aloud) {
            return self.talk.voice.say("Сначала выберите модель.", self.timbre());
        }
        self.follow();
        if aloud && self.desk.agent.host.ready().is_none() {
            self.talk.voice.say("Включаю модель, секунду.", self.timbre());
        } else if aloud {
            self.talk.voice.prepare(self.timbre());
        }
    }

    pub(super) fn read_message(&mut self, index: usize) {
        if let Some(message) = self.desk.current.messages.get(index) {
            self.talk.read(&message.content, voice_id(self.desk.settings.voice.timbre));
        }
    }

    fn read_aloud(&mut self) {
        let voice = self.timbre();
        let Some(aloud) = &mut self.talk.aloud else { return };
        let Some(chat) = self.desk.chat(&aloud.chat) else {
            return self.talk.quiet();
        };
        let idle = self.desk.agent.idle();
        let mut asks = false;
        while let Some(message) = chat.messages.get(aloud.at) {
            let whole = idle || aloud.at + 1 < chat.messages.len();
            if message.role == Role::Assistant {
                while let Some(line) = aloud.reader.next(&message.content, whole) {
                    self.talk.voice.say(line, voice);
                }
                if let Some(notice) = message.notice.as_ref().filter(|_| whole) {
                    self.talk.voice.say(notice, voice);
                }
                asks = message.content.trim_end().ends_with('?');
            }
            if !whole {
                break;
            }
            aloud.at += 1;
            aloud.reader = Reader::default();
        }
        if let State::Asking(question) = &self.desk.agent.state {
            if !std::mem::replace(&mut aloud.asked, true) {
                self.talk.voice.say(question.aloud(), voice);
                self.talk.voice.over();
                self.talk.listen_next = true;
            }
        } else if idle && self.desk.agent.addition.is_none() {
            self.talk.aloud = None;
            self.talk.listen_next = asks;
            self.talk.voice.over();
        } else {
            aloud.asked = false;
        }
    }

    pub(super) fn listening(&mut self, ui: &mut Ui) -> bool {
        let stage = self.talk.voice.stage();
        if stage == Stage::Idle {
            return false;
        }
        if stage == Stage::Listening {
            self.talk.levels.push_back(self.talk.voice.level());
            if self.talk.levels.len() > BARS {
                self.talk.levels.pop_front();
            }
        }
        ui.horizontal(|ui| {
            let text = if stage == Stage::Listening { "Слушаю" } else { "Разбираю слова" };
            ui.label(RichText::new(text).size(15.));
            ui.add_space(8.);
            let (rect, _) = ui.allocate_exact_size(vec2(BARS as f32 * 6., 34.), Sense::hover());
            let missing = BARS - self.talk.levels.len();
            for (i, level) in self.talk.levels.iter().enumerate() {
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

    pub(super) fn microphone(&mut self, ui: &mut Ui) {
        let hint = match keys(self.desk.settings.voice.key) {
            _ if !self.talk.installed => "Говорить голосом. Нужно один раз скачать модели".to_owned(),
            Some((_, name)) => format!("Сказать голосом ({name} из любой программы)"),
            None => "Сказать голосом".to_owned(),
        };
        if self.talk.speaking() {
            let mark = RichText::new(icon::SPEAKER_SLASH).size(18.);
            if theme::quiet(ui, mark, "Замолчать (Esc)").clicked() {
                self.talk.quiet();
            }
        } else if theme::quiet(ui, RichText::new(icon::MICROPHONE).size(18.), &hint).clicked() {
            self.talk_button();
        }
    }

    pub(super) fn attention(&mut self, ui: &mut Ui) {
        let voice = &self.desk.settings.voice;
        if !self.talk.installed || !voice.by_name || voice.name.trim().is_empty() {
            return;
        }
        let text = RichText::new(format!("{}  {}", icon::EAR, voice.name.trim())).size(13.);
        let hint = "Микрофон включён: помощник ждёт своё имя. Звук остаётся на компьютере и не сохраняется";
        if theme::quiet(ui, text, hint).clicked() {
            self.open_settings();
            self.tab = Tab::Voice;
        }
    }

    pub(super) fn voice_tab(&mut self, ui: &mut Ui) {
        if !self.talk.installed {
            return section(ui, "Говорить вместо того, чтобы печатать", "Нажали клавишу, сказали задачу, помощник сделал и ответил вслух. Распознаёт и говорит на этом компьютере, без интернета.", |ui| self.voice_card(ui));
        }
        section(ui, "Клавиша", "Работает из любой программы. Нажмите и говорите, конец фразы помощник поймёт сам.", |ui| {
            theme::pills(ui, &mut self.desk.settings.voice.key, &[
                (VoiceKey::F9, "F9"),
                (VoiceKey::Pause, "Pause"),
                (VoiceKey::CtrlAltJ, "Ctrl+Alt+J"),
                (VoiceKey::Off, "Без клавиши"),
            ]);
        });
        section(ui, "Отзываться на имя", "", |ui| {
            let voice = &mut self.desk.settings.voice;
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
            theme::switch(ui, &mut self.desk.settings.voice.aloud, "Отвечать вслух", "Когда задача сказана голосом. На вопросы помощника можно ответить «да», «нет» или «да, на всё»");
            ui.add_space(4.);
            ui.horizontal(|ui| {
                let timbres = [(Timbre::Man, "Мужской голос"), (Timbre::Woman, "Женский голос")];
                theme::pills(ui, &mut self.desk.settings.voice.timbre, &timbres);
                let speaking = self.talk.speaking();
                let (mark, name) = if speaking { (icon::STOP, "Хватит") } else { (icon::PLAY, "Послушать") };
                if theme::quiet(ui, format!("{mark}  {name}"), "").clicked() {
                    if speaking {
                        self.talk.quiet();
                    } else {
                        self.talk.read(SAMPLE, self.timbre());
                    }
                }
            });
        });
        ui.add_space(14.);
        ui.label(theme::weak("Микрофон и колонки берутся те, что выбраны в Windows. Видеопамять голос не занимает. Опасное действие нужно подтвердить словом «разрешаю»."));
    }

    pub(super) fn install_voice(&mut self, ctx: &egui::Context) {
        self.spawn(ctx, Kind::Voice, |out, stop| {
            voice::install(&voice::folder(), out, stop).map(Some)
        });
    }

    fn voice_card(&mut self, ui: &mut Ui) {
        let loading = self.job.as_ref().filter(|j| j.kind == Kind::Voice);
        let loading = loading.map(|j| (j.label.clone(), j.part.unwrap_or(0.), j.stop.clone()));
        theme::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            let Some((label, part, stop)) = loading else {
                ui.label("Слух и голос от Сбера: GigaAM и GigaEdge");
                ui.label(theme::weak(format!("Скачается {} МБ, один раз. Настраивать ничего не нужно.", voice::megabytes())));
                ui.add_space(4.);
                if theme::primary(ui, "Скачать голос").clicked() {
                    self.notice = None;
                    self.install_voice(ui.ctx());
                }
                return;
            };
            ui.label("Скачиваю голос");
            theme::progress(ui, "voice", part, f32::INFINITY);
            ui.horizontal(|ui| {
                ui.label(theme::weak(if label.is_empty() { "Подключаюсь".to_owned() } else { label }));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if theme::quiet(ui, "Отменить", "").clicked() {
                        stop.store(true, Ordering::Release);
                    }
                });
            });
        });
    }

    #[cfg(all(test, feature = "preview"))]
    pub(super) fn preview_listening(&mut self) {
        self.talk.installed = true;
        self.talk.voice.preview(Stage::Listening, 0.5);
        let wave = |i: usize| ((i as f32 * 0.55).sin() * (i as f32 * 0.13).cos()).abs();
        self.talk.levels = (0..BARS).map(wave).collect();
    }
}
