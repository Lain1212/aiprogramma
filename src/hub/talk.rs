//! Разговор вслух: услышать задачу, передать её помощнику и прочитать ответ.
use super::{Hub, Place, Sent};
use crate::{
    agent::{Decision, State},
    presence::{Hotkey, Keys},
    storage::{Role, Timbre, VoiceKey},
    voice::{self, News, Reader, Reply, Stage, Voice},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub struct Talk {
    voice: Voice,
    key: Option<Hotkey>,
    pressed: Arc<AtomicBool>,
    pub installed: bool,
    aloud: Option<Aloud>,
    listen_next: bool,
    wake: Arc<dyn Fn() + Send + Sync>,
}

struct Aloud {
    chat: String,
    at: usize,
    reader: Reader,
    asked: bool,
}

impl Talk {
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>, gentle: bool) -> Self {
        let dir = voice::folder();
        let ring = wake.clone();
        Self {
            installed: voice::installed(&dir),
            voice: Voice::new(dir, gentle, move || ring()),
            key: None,
            pressed: Arc::default(),
            aloud: None,
            listen_next: false,
            wake,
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

    pub fn stage(&self) -> Stage {
        self.voice.stage()
    }

    pub fn level(&self) -> f32 {
        self.voice.level()
    }

    pub fn listening(&self) -> bool {
        self.stage() == Stage::Listening
    }

    pub fn speaking(&self) -> bool {
        self.voice.speaking()
    }

    pub fn busy(&self) -> bool {
        self.stage() != Stage::Idle || self.speaking()
    }

    fn read(&mut self, text: &str, voice: &'static str) {
        self.quiet();
        let mut reader = Reader::default();
        while let Some(line) = reader.next(text, true) {
            self.voice.say(line, voice);
        }
    }

    #[cfg(all(test, feature = "preview"))]
    pub fn preview(&mut self) {
        self.installed = true;
        self.voice.preview(Stage::Listening, 0.5);
    }
}

pub fn key_name(key: VoiceKey) -> Option<&'static str> {
    keys(key).map(|(_, name)| name)
}

fn keys(key: VoiceKey) -> Option<(Keys, &'static str)> {
    Some(match key {
        VoiceKey::F9 => (Keys::F9, "F9"),
        VoiceKey::Pause => (Keys::PAUSE, "Pause"),
        VoiceKey::CtrlAltJ => (Keys::CTRL_ALT_J, "Ctrl+Alt+J"),
        VoiceKey::Off => return None,
    })
}

impl Hub {
    fn timbre(&self) -> &'static str {
        match self.desk.settings.voice.timbre {
            Timbre::Woman => "voice_1",
            Timbre::Man => "voice_2",
        }
    }

    pub(super) fn tune_voice(&mut self) {
        self.talk.key = None;
        if !self.talk.installed {
            return;
        }
        let voice = &self.desk.settings.voice;
        if let Some((keys, name)) = keys(voice.key) {
            let (pressed, wake) = (self.talk.pressed.clone(), self.talk.wake.clone());
            self.talk.key = Hotkey::register(keys, move || {
                pressed.store(true, Ordering::Release);
                wake();
            });
            if self.talk.key.is_none() {
                self.notice = Some(format!("{name} уже занята другой программой. Клавишу для голоса можно сменить в настройках"));
            }
        }
        let name = voice.name.trim().to_owned();
        self.talk.voice.answer_to((voice.by_name && !name.is_empty()).then_some(name));
    }

    pub fn talk_button(&mut self) {
        if !self.talk.installed {
            self.place = Some(Place::Voice);
            return;
        }
        match self.talk.stage() {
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
        self.place = Some(Place::Chat);
        let aloud = self.desk.settings.voice.aloud;
        if !matches!(self.submit(text, aloud), Sent::Begun | Sent::Added) {
            return self.talk.voice.say("Сначала выберите модель.", self.timbre());
        }
        self.follow();
        if aloud && self.desk.agent.host.ready().is_none() {
            self.talk.voice.say("Включаю модель, секунду.", self.timbre());
        } else if aloud {
            self.talk.voice.prepare(self.timbre());
        }
    }

    pub fn read_message(&mut self, index: usize) {
        let voice = self.timbre();
        if let Some(message) = self.desk.current.messages.get(index) {
            self.talk.read(&message.content, voice);
        }
    }

    pub fn try_voice(&mut self) {
        let voice = self.timbre();
        self.talk.read("Привет! Я слышу вас и отвечаю прямо с этого компьютера.", voice);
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
}
