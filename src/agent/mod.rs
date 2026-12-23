mod act;
mod again;
mod clean;
pub mod context;
mod crew;
mod files;
mod foreign;
mod goal;
mod guard;
mod judge;
pub mod kinds;
pub mod lesson;
mod names;
pub mod parcels;
pub mod policy;
mod prompt;
mod recall;
pub mod recap;
mod rescue;
mod shell;
mod strangers;
mod talk;
pub mod tools;
pub mod undo;
mod watch;

use crate::{
    agenda::Agenda,
    archive::Archive,
    browser::{self, Browser},
    computer::{Computer, DesktopAction},
    host::{Host, Signal},
    journal::Trail,
    mcp::{Offer, Servers},
    plugins::Skill,
    pointer,
    runtime::Config,
    storage::{AppSettings, AppStore, ChatMessage, ChatThread, Mode, Project, Role, ToolCall},
};
use act::{LOGINS, PORTION, PRIVATE, given};
pub use crew::{Helper, Stage};
pub use guard::Aside;
use parcels::Parcels;
use prompt::{Key, Setup};
use serde_json::json;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet, VecDeque},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    time::Instant,
};
use tools::Tool;

#[derive(Debug, Default)]
pub struct Output {
    pub text: String,
    pub image: Option<Vec<u8>>,
    pub failed: bool,
    pub observation: bool,
    /// Действие подтверждено, разбирать в ответе нечего.
    pub settled: bool,
    /// Команда ничего не меняла.
    pub looked: bool,
    pub changed: bool,
    /// Это ещё не ответ: сначала агент решает, что делать дальше.
    pub aside: Option<Aside>,
}

impl Output {
    pub fn done(text: String) -> Self {
        Self { settled: true, ..Self::text(text) }
    }

    pub fn text(text: String) -> Self {
        Self { text, ..Self::default() }
    }
}

#[derive(Clone, Debug)]
pub struct Question {
    /// Чтобы ответ на прошлый вопрос не разрешил следующее действие.
    pub id: u64,
    pub title: String,
    pub detail: String,
    pub danger: Option<&'static str>,
    pub window: bool,
    tool: Tool,
    /// Заголовок рассказывает, что сделает команда, а не повторяет её.
    told: bool,
    replaces: bool,
}

impl Question {
    /// Где и что поменяется: место, было, станет.
    pub fn change(&self) -> Option<(String, Cow<'_, str>, Cow<'_, str>)> {
        match &self.tool {
            Tool::Edit { path, old, new, .. } => {
                Some((path.display().to_string(), old.into(), new.into()))
            }
            Tool::Write { path, content } => {
                let note =
                    if self.replaces { " · файл уже есть и будет заменён целиком" } else { "" };
                Some((format!("{}{note}", path.display()), "".into(), content.into()))
            }
            Tool::Learn(lesson) => {
                let old = lesson.old.as_ref().map(lesson::shown).unwrap_or_default();
                let note = if old.is_empty() { "" } else { " · уже есть и будет заменён" };
                let place = format!("Навык «{}»{note}", lesson.name);
                Some((place, old.into(), lesson::shown(&lesson.recipe).into()))
            }
            _ => None,
        }
    }

    pub fn place(&self) -> &'static str {
        if matches!(self.tool, Tool::Browse(_)) { "Разрешить на этом сайте" } else { "Разрешить в этом окне" }
    }

    pub fn aloud(&self) -> String {
        let what = match &self.tool {
            Tool::Command { .. } if !self.told => "Нужно выполнить команду, она на экране",
            _ => &self.title,
        };
        match self.danger {
            Some(why) => format!("{what}. Осторожно. {why}. Скажите «разрешаю» или «нет»."),
            None => format!("{what}. Разрешаете?"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Once,
    More,
    Deny,
}

#[derive(Debug, Default)]
pub enum State {
    #[default]
    Idle,
    Waiting,
    Thinking {
        reading: Option<f32>,
        tool: Option<String>,
    },
    Asking(Question),
    Working(String),
}

pub struct Env<'a> {
    pub settings: &'a AppSettings,
    pub store: &'a AppStore,
    pub skills: &'a [Skill],
    /// Навыки, о которых этому чату сказано в самом начале. Посреди разговора список не меняется.
    pub listed: &'a [Skill],
    pub project: Option<&'a Project>,
    /// Остальные чаты: в них можно искать прошлые разговоры.
    pub others: [&'a [ChatThread]; 3],
}

impl<'a> Env<'a> {
    pub fn workspace(&self) -> &'a str {
        let own = self.project.map_or("", |project| project.workspace.trim());
        if own.is_empty() { &self.settings.workspace } else { own }
    }
}

#[derive(Default)]
struct Turn {
    id: String,
    granted: bool,
    sites: HashSet<String>,
    guard: guard::Guard,
    steps: usize,
    bad: usize,
    blank: bool,
    overflow: usize,
    repeats: HashMap<u64, usize>,
    errors: HashMap<String, usize>,
    queue: VecDeque<ToolCall>,
    /// Вызовы из того же ответа, которым не хватило места в этом ходе.
    later: VecDeque<ToolCall>,
    /// Вызов, на котором ответ оборвался.
    torn: Option<String>,
    snapshot: Option<String>,
    target: String,
    window: Option<u64>,
    halt: Option<&'static str>,
    watch: watch::Watch,
    way: goal::Way,
    last: bool,
    doubt: bool,
    smooth: bool,
    skipped: bool,
    proven: bool,
    thinking: Option<Instant>,
    started: Option<Instant>,
    trail: Trail,
    /// Модель в этой задаче не участвует: ответ — это итог последнего действия.
    alone: bool,
    /// Движок упал, и об этом ещё не сказано в чате.
    fell: bool,
}

pub struct Agent {
    pub host: Host,
    pub state: State,
    pub chat_id: String,
    pub speed: f32,
    computer: Computer,
    browser: Browser,
    archive: Archive,
    turn: Turn,
    crew: Option<crew::Crew>,
    ratio: f32,
    sent: usize,
    system: Option<(Key, String)>,
    warmed: Option<Setup>,
    tx: Sender<(u64, anyhow::Result<Output>)>,
    rx: Receiver<(u64, anyhow::Result<Output>)>,
    job: u64,
    cancel: Arc<AtomicBool>,
    pending_action: Option<DesktopAction>,
    visit: Option<browser::Request>,
    pub addition: Option<ChatMessage>,
    pub parcels: Parcels,
    pub agenda: Agenda,
    pub servers: Servers,
    offer: Arc<Offer>,
    pub stopped: bool,
    /// Появился новый навык: стол должен его подключить.
    pub learned: bool,
    questions: u64,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Agent {
    pub fn new(data: &Path, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (tx, rx) = mpsc::channel();
        let servers = Servers::open(data, wake.clone());
        crate::cage::recover();
        Self {
            host: Host::new(wake.clone()),
            state: State::Idle,
            chat_id: String::new(),
            speed: 0.,
            computer: Computer::default(),
            browser: Browser::new(crate::paths::browser()),
            archive: Archive::default(),
            turn: Turn::default(),
            crew: None,
            ratio: 2.2,
            sent: 0,
            system: None,
            warmed: None,
            tx,
            rx,
            job: 0,
            cancel: Arc::default(),
            pending_action: None,
            visit: None,
            addition: None,
            parcels: Parcels::default(),
            agenda: Agenda::default(),
            offer: servers.offer(),
            servers,
            stopped: false,
            learned: false,
            questions: 0,
            wake,
        }
    }

    pub fn idle(&self) -> bool {
        matches!(self.state, State::Idle)
    }

    /// До конца этой задачи обычные действия не требуют вопросов.
    pub fn trust(&mut self) {
        self.turn.granted = true;
    }

    pub fn shortcut(&self) -> bool {
        self.computer.shortcut()
    }

    pub fn forget_instructions(&mut self) {
        self.system = None;
        self.warmed = None;
    }

    /// Берётся за последнее сообщение чата или продолжает работу, которую прервали.
    pub fn begin(&mut self, chat: &mut ChatThread, env: &Env) {
        self.chat_id = chat.id.clone();
        self.stopped = false;
        self.turn = Turn {
            id: uuid::Uuid::new_v4().to_string(),
            started: Some(Instant::now()),
            trail: undo::trail(chat, env),
            ..Turn::default()
        };
        self.survey();
        pointer::begin(env.settings.pointer && env.settings.mode != Mode::Chat);
        if env.settings.mode != Mode::Chat {
            judge::warm();
        }
        if self.wonders(chat, env) {
            return self.wonder(chat, env);
        }
        self.set_out(chat, env);
    }

    fn set_out(&mut self, chat: &mut ChatThread, env: &Env) {
        if self.aim(chat) {
            self.summon(chat, env);
        } else {
            self.pick_up(chat);
        }
        self.generate(chat, env);
    }

    /// Список чужих инструментов меняется только между задачами: иначе модель перечитывала бы разговор заново.
    fn survey(&mut self) {
        self.servers.tend();
        let offer = self.servers.offer();
        if !Arc::ptr_eq(&offer, &self.offer) {
            self.offer = offer;
            self.warmed = None;
        }
    }

    fn summon(&mut self, chat: &mut ChatThread, env: &Env) {
        let Some(last) = chat.messages.last().filter(|m| m.role == Role::User) else { return };
        let Some(skill) = called(env.skills, &last.content) else { return };
        let tool = Tool::Skill { name: skill.name.clone() };
        self.pose(chat, kinds::SKILL, json!({"name":skill.name}).to_string());
        self.record(chat, env, &tool.title(), taught(env.skills, &skill.name), false);
    }

    /// Вызов, который за модель сделало приложение.
    fn pose(&mut self, chat: &mut ChatThread, name: &str, arguments: String) {
        let id = uuid::Uuid::new_v4().to_string();
        let call = ToolCall { id, name: name.into(), arguments };
        let mut message = ChatMessage::new(Role::Assistant, "");
        message.calls.push(call.clone());
        chat.push(message);
        self.turn.queue.push_back(call);
    }

    pub fn add(&mut self, chat: &mut ChatThread, env: &Env, text: &str, mut images: Vec<String>) {
        let waiting = self.addition.get_or_insert_with(|| ChatMessage::new(Role::User, ""));
        if !waiting.content.is_empty() && !text.is_empty() {
            waiting.content.push('\n');
        }
        waiting.content.push_str(text);
        waiting.images.append(&mut images);
        if self.crew.is_some() {
            return;
        }
        match &self.state {
            State::Waiting => {
                self.heed(chat, env);
            }
            State::Thinking { .. } => self.interrupt(chat, env),
            State::Asking(question) => {
                let title = question.tool.title();
                let why = "Пользователь не разрешил это действие и вместо ответа дописал задачу.";
                self.record(chat, env, &title, Output::text(why.into()), true);
                self.heed(chat, env);
            }
            State::Idle | State::Working(_) => (),
        }
    }

    fn interrupt(&mut self, chat: &mut ChatThread, env: &Env) {
        let State::Thinking { tool, .. } = &self.state else { return };
        let Some(last) = chat.messages.last() else { return };
        if self.addition.is_none() || tool.is_none() && !last.content.is_empty() {
            return;
        }
        self.host.cancel();
        if last.is_blank() && last.thinking.is_empty() {
            chat.messages.pop();
        }
        self.heed(chat, env);
    }

    fn heed(&mut self, chat: &mut ChatThread, env: &Env) -> bool {
        let Some(mut message) = self.addition.take() else { return false };
        if let Some(asked) = self.turn.way.unplaced().and_then(|at| chat.messages.get_mut(at)) {
            if !asked.content.is_empty() && !message.content.is_empty() {
                asked.content.push('\n');
            }
            asked.content.push_str(&message.content);
            asked.images.append(&mut message.images);
            self.generate(chat, env);
            return true;
        }
        let unmade = self.unmade();
        self.skip_rest(chat, env, "Не выполнялось: пользователь дополнил задачу.");
        goal::hint(chat, &unmade);
        message.added = true;
        chat.push(message);
        let Turn { id, granted, sites, guard, started, snapshot, target, window, trail, way, .. } =
            std::mem::take(&mut self.turn);
        let (guard, way) = (guard.kept(), way.afresh());
        self.turn =
            Turn { id, granted, sites, guard, started, snapshot, target, window, trail, way, ..Turn::default() };
        self.generate(chat, env);
        true
    }

    pub fn tick(&mut self, chat: &mut ChatThread, env: &Env) -> bool {
        let mut changed = false;
        while let Some(signal) = self.host.poll() {
            changed |= !self.idle();
            match signal {
                Signal::Ready => self.revived(chat, env),
                Signal::Fell => self.fallen(chat),
                Signal::Delta(delta) if self.crew.is_some() => self.overhear(delta),
                Signal::Done(result) if self.crew.is_some() => {
                    self.helper_answered(chat, env, result)
                }
                Signal::Delta(delta) => {
                    self.append(chat, delta);
                    self.interrupt(chat, env);
                }
                Signal::Done(result) => self.answered(chat, env, result),
                Signal::Down(error) if self.needs_model() => self.finish(chat, Some(error)),
                Signal::Down(_) => (),
            }
        }
        while let Ok((job, result)) = self.rx.try_recv() {
            if job == self.job && matches!(self.state, State::Working(_)) {
                changed = true;
                let mut output = result.unwrap_or_else(|e| Output {
                    failed: true,
                    ..Output::text(format!("{e:#}"))
                });
                match output.aside.take() {
                    Some(aside) => self.guarded(chat, env, aside, output),
                    None if self.crew.is_some() => self.errand_done(chat, env, output),
                    None => self.completed(chat, env, output),
                }
            }
        }
        if self.computer.interrupted() && !self.idle() {
            self.stop(chat, "Остановлено клавишами Ctrl+Alt+F8");
            changed = true;
        }
        while let Some(event) = self.computer.poll() {
            changed = true;
            self.desktop(chat, env, event);
        }
        while let Some(event) = self.browser.poll() {
            changed = true;
            self.visited(chat, env, event);
        }
        if self.idle() {
            self.survey();
            self.warm(env);
            self.host.rest(env.settings.auto_stop_minutes);
        }
        changed
    }

    pub fn stop(&mut self, chat: &mut ChatThread, note: &str) {
        if self.idle() {
            return;
        }
        self.stopped = true;
        self.host.cancel();
        self.cancel.store(true, Ordering::Release);
        self.job += 1;
        self.finish(chat, Some(note.to_owned()));
    }

    #[cfg(all(test, feature = "preview"))]
    pub fn preview_question(&mut self, chat: &str, command: &str, danger: bool) {
        self.chat_id = chat.to_owned();
        let tool = Tool::Command { command: command.into(), dir: "D:\\Logs".into(), seconds: 120 };
        self.ask(tool, danger.then_some("Команда удаляет файлы без корзины"), false);
    }

    #[cfg(all(test, feature = "preview"))]
    pub fn preview_helpers(&mut self, tasks: &[&str]) {
        self.crew = Some(crew::Crew::preview(tasks));
        self.state = State::Working("Помощник 2 из 3".into());
    }

    fn finish(&mut self, chat: &mut ChatThread, notice: Option<String>) {
        self.close(chat, notice.is_none());
        self.state = State::Idle;
        self.turn = Turn::default();
        crate::cage::close();
        self.crew = None;
        self.pending_action = None;
        self.visit = None;
        self.computer.stop();
        self.browser.cancel();
        pointer::rest();
        let blank = chat.messages.last().is_some_and(|m| {
            m.role == Role::Assistant && m.is_blank() && m.thinking.is_empty()
        });
        match notice {
            Some(notice) => {
                if chat.messages.last().is_none_or(|m| m.role != Role::Assistant) {
                    chat.push(ChatMessage::new(Role::Assistant, ""));
                }
                if let Some(last) = chat.messages.last_mut() {
                    last.notice = Some(notice);
                }
            }
            None if blank => {
                chat.messages.pop();
            }
            None => (),
        }
    }
}

pub fn config(settings: &AppSettings) -> Config {
    Config {
        model: settings.model_path.clone(),
        server: settings.llama_server_path.clone(),
        mmproj: settings.mmproj.clone(),
        context: settings.context,
        gentle: settings.gentle,
    }
}

fn called<'a>(skills: &'a [Skill], text: &str) -> Option<&'a Skill> {
    let name = text.trim_start().strip_prefix('/')?.split(char::is_whitespace).next()?;
    let name = name.to_lowercase();
    skills.iter().find(|skill| skill.name == name)
}

fn taught(skills: &[Skill], name: &str) -> Output {
    let wanted = name.to_lowercase();
    let result = match skills.iter().find(|skill| skill.name == wanted) {
        Some(skill) => skill.read(),
        None if skills.is_empty() => Err(anyhow::anyhow!("Подключённых навыков нет")),
        None => {
            let names: Vec<_> = skills.iter().map(|skill| skill.name.as_str()).collect();
            Err(anyhow::anyhow!("Навыка «{name}» нет. Доступны: {}", names.join(", ")))
        }
    };
    match result {
        Ok(text) => Output::text(text),
        Err(e) => Output { failed: true, ..Output::text(format!("{e:#}")) },
    }
}

#[cfg(test)]
mod tests;
