//! Помощник целиком: чаты, модель, голос, телефон и загрузки. Живёт в своём потоке и не зависит от
//! окна: окно только показывает его и передаёт просьбы.
mod bell;
mod line;
mod link;
mod loads;
mod plans;
mod talk;
#[cfg(test)]
mod tests;

pub use bell::Bell;
pub use line::Line;
pub use loads::Kind;
pub use plans::{Plans, SNOOZE};
pub use talk::{Talk, key_name};

use crate::{
    agent::State,
    computer,
    desk::Desk,
    front::Front,
    images,
    jobs::Jobs,
    paths,
    phone::Phone,
    platform,
    plugins::{self, Plugin},
    presence::{
        Choice, Hotkey, Keys,
        grab::{self, Grabbed},
    },
    storage::{AppSettings, ChatMessage, ChatThread, Role},
    text, update,
};
use anyhow::{Result, ensure};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

/// Как часто проверять модель, даже если ничего не происходит: её пора выключить или сохранить чат.
const OFTEN: Duration = Duration::from_secs(2);
const SELDOM: Duration = Duration::from_secs(60);

pub type Shared = Arc<Mutex<Hub>>;

/// То, что пользователь пишет, но ещё не отправил.
#[derive(Default)]
pub struct Draft {
    pub text: String,
    pub images: Vec<String>,
    pub editing: Option<Editing>,
}

pub struct Editing {
    pub index: usize,
    /// Что было в поле до того, как взялись менять старое сообщение.
    before: String,
}

/// Куда окну стоит перейти.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Chat,
    Voice,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sent {
    Begun,
    Added,
    NoModel,
    No,
}

/// Что сказать пользователю, который смотрит в другую сторону.
#[derive(Debug, PartialEq, Eq)]
pub struct Told {
    pub title: &'static str,
    pub text: String,
}

pub struct Turn {
    pub changed: bool,
    pub told: Option<Told>,
    pub rest: Duration,
}

pub struct Hub {
    pub desk: Desk,
    pub draft: Draft,
    pub talk: Talk,
    pub jobs: Jobs<Kind>,
    pub plans: Plans,
    /// Строка поверх чужой программы, пока она на экране.
    pub line: Option<Line>,
    pub plugins: Vec<Plugin>,
    pub update: update::Check,
    /// Скачанная новая версия, которую осталось запустить.
    pub fresh: Option<PathBuf>,
    pub notice: Option<String>,
    pub place: Option<Place>,
    /// Пусто, только если не удалось создать ключ этого компьютера.
    pub phone: Option<Phone>,
    /// Пока тянут ползунок, настройки не сохраняются.
    pub dragging: bool,
    saved: AppSettings,
    summon: Option<Hotkey>,
    /// Нажатия клавиш строки и то, что было выделено в этот момент.
    calls: (Sender<Grabbed>, Receiver<Grabbed>),
    /// Модель, которую просили скачать последней: её и включать.
    wanted: Option<Kind>,
    told: bool,
    awake: bool,
    bell: Bell,
    front: Front,
}

pub fn lock(hub: &Shared) -> MutexGuard<'_, Hub> {
    hub.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Без помощника окно было бы пустой картинкой, поэтому его поломка закрывает программу целиком.
struct Fuse;

impl Drop for Fuse {
    fn drop(&mut self) {
        if thread::panicking() {
            std::process::abort();
        }
    }
}

/// Запускает помощника. Поток закончится, когда позвонят `Bell::finish`.
pub fn work(hub: Shared, quiet: bool) -> std::io::Result<JoinHandle<()>> {
    let (bell, front) = {
        let hub = lock(&hub);
        (hub.bell.clone(), hub.front.clone())
    };
    thread::Builder::new().name("hub".into()).spawn(move || {
        let _fuse = Fuse;
        lock(&hub).begin(quiet);
        let mut rest = Duration::ZERO;
        loop {
            let rung = bell.wait(rest);
            if rung.over {
                return lock(&hub).close();
            }
            let turn = lock(&hub).turn();
            if rung.news || turn.changed {
                front.repaint();
            }
            if let Some(told) = turn.told {
                front.tell(told.title, &told.text);
            }
            rest = turn.rest;
        }
    })
}

impl Hub {
    pub fn open(data: PathBuf, bell: Bell, front: Front) -> Result<Self> {
        let wake: Arc<dyn Fn() + Send + Sync> = {
            let bell = bell.clone();
            Arc::new(move || bell.ring())
        };
        let (desk, broken) = Desk::open(data.clone(), wake.clone())?;
        let talk = Talk::new(wake.clone(), desk.settings.gentle);
        let name = sysinfo::System::host_name().unwrap_or_else(|| "Компьютер".into());
        let ears = talk.ears();
        let phone = Phone::new(&data, paths::downloads(), name, ears, computer::screen, wake.clone());
        let mut hub = Self {
            saved: desk.settings.clone(),
            desk,
            draft: Draft::default(),
            talk,
            jobs: Jobs::new(wake),
            plans: Plans::default(),
            line: None,
            plugins: Vec::new(),
            update: update::Check::default(),
            fresh: None,
            notice: (broken > 0).then(|| {
                format!("Не прочитано чатов: {broken}. Файлы сохранены рядом с пометкой .broken")
            }),
            place: None,
            phone: phone.ok(),
            dragging: false,
            summon: None,
            calls: mpsc::channel(),
            wanted: None,
            told: true,
            awake: false,
            bell,
            front,
        };
        hub.refresh_plugins();
        hub.desk.recall_model();
        hub.desk.look_for_vision();
        Ok(hub)
    }

    /// Занимает клавиши, сеть и микрофон, если они нужны по настройкам.
    fn begin(&mut self, quiet: bool) {
        self.listen();
        self.tune_voice();
        if self.desk.settings.phone {
            self.tune_phone();
        }
        if self.desk.settings.preload && !quiet {
            self.desk.start_model();
        }
        if update::expected() {
            self.look_for_update();
        }
        self.front.repaint();
    }

    /// Смотрит, что нового, и делает следующий шаг.
    pub fn turn(&mut self) -> Turn {
        self.collect();
        self.serve_phone();
        while let Ok(grabbed) = self.calls.1.try_recv() {
            self.call_line(grabbed);
        }
        let ticked = self.desk.tick();
        let mut changed = !matches!(ticked, Ok(false));
        self.report(|_| ticked.map(drop));
        if self.desk.agent.idle() && self.desk.agent.addition.is_some() {
            self.unqueue();
            changed = true;
        }
        self.converse();
        let ahead = self.keep_time();
        self.keep_awake();
        changed |= self.apply();
        let again = self.show_phone();
        let rest = if self.desk.agent.host.running() { OFTEN } else { SELDOM };
        let rest = again.into_iter().chain(ahead).fold(rest, Duration::min);
        Turn { changed, told: self.tell(), rest }
    }

    /// Компьютер не засыпает, пока есть чего ждать: задачу, телефон, загрузку или событие.
    fn keep_awake(&mut self) {
        let waits = self.desk.agent.agenda.waits() || self.jobs.find(|_| true).is_some();
        let awake = waits || self.desk.settings.phone || !self.desk.agent.idle();
        if std::mem::replace(&mut self.awake, awake) != awake {
            platform::stay_awake(awake);
        }
    }

    fn close(&mut self) {
        self.halt("Приложение закрыли");
        let _ = self.desk.save();
        self.apply();
        self.desk.agent.host.stop();
    }

    /// Изменившиеся настройки начинают действовать и ложатся на диск.
    fn apply(&mut self) -> bool {
        if self.dragging || self.desk.settings == self.saved {
            return false;
        }
        let old = std::mem::replace(&mut self.saved, self.desk.settings.clone());
        let new = &self.saved;
        let engine = (new.context, new.gentle) != (old.context, old.gentle);
        let line = new.line != old.line;
        let phone = (new.phone, new.away, &new.relay) != (old.phone, old.away, &old.relay);
        let (voice, stay) = (new.voice != old.voice, new.stay != old.stay);
        if engine && self.desk.agent.host.running() {
            self.halt("Настройки модели изменились");
            self.desk.agent.host.stop();
        }
        if line {
            self.listen();
        }
        if phone {
            self.tune_phone();
        }
        if voice {
            self.tune_voice();
        }
        if stay {
            self.front.stay(self.desk.settings.stay);
        }
        self.desk.store.keep_pictures_in(&self.desk.settings.pictures);
        self.saved = self.desk.settings.clone();
        self.report(|hub| hub.desk.store.save_settings(&hub.desk.settings));
        true
    }

    fn listen(&mut self) {
        self.summon = None;
        if self.desk.settings.line {
            let (calls, bell) = (self.calls.0.clone(), self.bell.clone());
            self.summon = Hotkey::register(Keys::SUMMON, move || {
                let _ = calls.send(grab::grab());
                bell.ring();
            });
            if self.summon.is_none() {
                self.desk.settings.line = false;
                self.notice = Some(
                    "Строка поверх программ выключена: Ctrl+Alt+Пробел занято другой программой".into(),
                );
            }
        }
    }

    /// Помощник закончил или ждёт ответа: об этом нужно сказать один раз.
    fn tell(&mut self) -> Option<Told> {
        let asks = matches!(self.desk.agent.state, State::Asking(_));
        let waits = asks || self.desk.agent.idle();
        let before = std::mem::replace(&mut self.told, waits);
        let news = waits && !before;
        let stopped = !asks && self.desk.agent.stopped;
        let line = self.line.as_ref().and_then(|line| line.chat.as_deref());
        let seen = line == Some(self.desk.agent.chat_id.as_str());
        if !news || stopped || seen || !self.desk.settings.flash {
            return None;
        }
        if let State::Asking(question) = &self.desk.agent.state {
            return Some(Told { title: "Нужно разрешение", text: text::clip(&question.title, 200) });
        }
        let chat = self.desk.chat(&self.desk.agent.chat_id)?;
        let last = chat.messages.iter().rev().find(|m| m.role == Role::Assistant)?;
        let said = if last.content.is_empty() { last.notice.as_deref()? } else { &last.content };
        let line = said.split_whitespace().collect::<Vec<_>>().join(" ");
        Some(Told { title: "Готово", text: text::clip(&line, 200) })
    }

    /// Окно закрыли, а программа осталась. Один раз объясняет, где она.
    pub fn stayed(&mut self) {
        if !std::mem::replace(&mut self.desk.settings.stay_told, true) {
            self.front.tell(
                "Я остаюсь здесь",
                "Доделаю начатое и отвечу телефону. Закрыть совсем: правая кнопка на этом значке, «Выйти»",
            );
        }
        self.dragging = false;
        self.bell.nudge();
    }

    /// Выбрали в меню значка у часов.
    pub fn chosen(&mut self, choice: Choice) {
        match choice {
            Choice::New => {
                self.new_chat("");
                self.place = Some(Place::Chat);
            }
            Choice::Stop => self.halt("Остановлено"),
            Choice::Power => self.power(!self.desk.agent.host.running()),
            Choice::Open | Choice::Exit => (),
        }
        self.bell.ring();
    }

    pub fn power(&mut self, on: bool) {
        if on {
            self.desk.start_model();
        } else {
            self.halt("Модель выключили");
            self.desk.agent.host.stop();
        }
    }

    pub fn report(&mut self, f: impl FnOnce(&mut Self) -> Result<()>) {
        if let Err(e) = f(self) {
            self.notice = Some(format!("{e:#}"));
        }
    }

    pub fn refresh_plugins(&mut self) {
        self.plugins = plugins::installed(&paths::plugins());
        self.share_plugins();
    }

    /// Навыки и серверы включённых плагинов достаются помощнику.
    pub fn share_plugins(&mut self) {
        self.desk.connect(&self.plugins);
        self.desk.agent.servers.offered(plugins::servers(&self.plugins, &paths::plugins()));
    }

    pub fn choose_model(&mut self, path: &Path) {
        self.wanted = None;
        if self.desk.settings.model_path != path.to_string_lossy() {
            self.settle();
        }
        self.desk.choose_model(path);
    }

    /// Замолчать и вернуть в поле ввода то, что ещё не отправлено помощнику.
    pub fn settle(&mut self) {
        self.talk.quiet();
        self.unqueue();
    }

    pub fn halt(&mut self, why: &str) {
        self.settle();
        self.desk.stop(why);
    }

    pub fn send(&mut self) -> Sent {
        let text = self.draft.text.trim().to_owned();
        let before = self.draft.editing.as_ref().map(|e| e.before.clone()).unwrap_or_default();
        let sent = self.submit(text, false);
        if matches!(sent, Sent::Begun | Sent::Added) {
            self.draft.text = before;
            self.talk.quiet();
        }
        sent
    }

    fn submit(&mut self, text: String, spoken: bool) -> Sent {
        if text.is_empty() && self.draft.images.is_empty() {
            return Sent::No;
        }
        let busy = !self.desk.agent.idle();
        if busy && (!self.desk.working_here() || self.draft.editing.is_some()) {
            return Sent::No;
        }
        if self.desk.settings.model_path.is_empty() {
            return Sent::NoModel;
        }
        let mut message = ChatMessage::new(Role::User, text);
        message.spoken = spoken;
        message.images = std::mem::take(&mut self.draft.images);
        let id = self.desk.current.id.clone();
        let result = match self.draft.editing.take() {
            Some(editing) => self.desk.rewrite(&id, editing.index, message),
            None => self.desk.send(&id, message),
        };
        self.report(|_| result);
        if busy { Sent::Added } else { Sent::Begun }
    }

    pub fn unqueue(&mut self) {
        let Some(mut waiting) = self.desk.agent.addition.take() else { return };
        if !self.draft.text.is_empty() && !waiting.content.is_empty() {
            waiting.content.push('\n');
        }
        self.draft.text.insert_str(0, &waiting.content);
        waiting.images.append(&mut self.draft.images);
        self.draft.images = waiting.images;
    }

    pub fn edit(&mut self, index: usize) {
        self.cancel_edit();
        let Some(message) = self.desk.current.messages.get(index) else { return };
        let before = std::mem::replace(&mut self.draft.text, message.content.clone());
        self.draft.editing = Some(Editing { index, before });
    }

    pub fn cancel_edit(&mut self) {
        if let Some(editing) = self.draft.editing.take() {
            self.draft.text = editing.before;
        }
    }

    /// Открывает чат, а прежний возвращает в список.
    pub fn open_chat(&mut self, chat: ChatThread) {
        self.cancel_edit();
        let before = std::mem::replace(&mut self.desk.current, chat);
        if !before.messages.is_empty() {
            self.report(|hub| hub.desk.store.save_chat(&before));
            self.desk.chats.push(before);
            self.desk.chats.sort_by_key(|c| std::cmp::Reverse(c.updated_at));
        }
    }

    pub fn new_chat(&mut self, project: &str) {
        let mut chat = ChatThread::blank();
        chat.project = project.to_owned();
        self.open_chat(chat);
    }

    pub fn save_projects(&mut self) {
        self.report(|hub| hub.desk.store.save_projects(&hub.desk.projects));
    }

    /// Теперь файлы открытого проекта лежат здесь.
    pub fn place_project(&mut self, folder: &Path) {
        let id = &self.desk.current.project;
        if let Some(project) = self.desk.projects.iter_mut().find(|project| project.id == *id) {
            project.workspace = folder.to_string_lossy().into_owned();
            self.save_projects();
        }
    }

    pub fn attach(&mut self, bytes: Result<Vec<u8>>) {
        self.report(|hub| {
            ensure!(hub.draft.images.len() < 6, "Не больше шести картинок в сообщении");
            let name = hub.desk.store.save_image(&images::shrink(&bytes?)?)?;
            hub.draft.images.push(name);
            Ok(())
        });
    }

    pub fn attach_path(&mut self, path: &Path) {
        let picture = path.extension().is_some_and(|x| {
            ["png", "jpg", "jpeg"].iter().any(|e| x.eq_ignore_ascii_case(e))
        });
        if picture {
            return self.attach(std::fs::read(path).map_err(Into::into));
        }
        let text = &mut self.draft.text;
        if !text.is_empty() && !text.ends_with(char::is_whitespace) {
            text.push(' ');
        }
        text.push_str(&format!("\"{}\" ", path.display()));
    }
}
