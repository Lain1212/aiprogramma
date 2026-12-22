pub mod context;
mod crew;
mod files;
mod names;
pub mod policy;
mod prompt;
mod shell;
pub mod tools;
mod watch;

use crate::{
    browser::{self, Browser},
    chat::{Delta, Failure, Finish, Reply},
    computer::{self, Approval, Computer, Consent, DesktopAction, Observation},
    host::{Host, Signal},
    plugins::Skill,
    pointer,
    runtime::{Config, Ready},
    storage::{
        AppSettings, AppStore, ChatMessage, ChatThread, Level, Mode, Outcome, Project, Role,
        ToolCall, ToolResult,
    },
};
pub use crew::{Helper, Stage};
use policy::{Places, Risk};
use prompt::{Key, Setup, instructions};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::Instant,
};
use tools::{Access, Tool};
use watch::Advice;

const MAX_STEPS: usize = 100;
const STEP_THOUGHTS: usize = 200;
const DOUBT_THOUGHTS: usize = 500;
const LEAST_THOUGHTS: usize = 150;
const LEAST_STEP: usize = 60;
const SLOW_PACE: f32 = 8.;
const FAILED: &str = "Не выполнялось: предыдущий шаг не удался.";
const PRIVATE: &str = "Это служебная папка приложения: переписка, настройки, журнал. Ответа на задачу там нет, а всё важное из разговора у тебя уже есть";
const LOGINS: &str = "Профиль браузера закрыт: в нём пароли и входы пользователя. Не читай его, не копируй и не запускай браузер заново";
const ROBOT: &str = "Проверку «я не робот» проходит только пользователь. Попроси его сделать это в окне браузера и остановись";

#[derive(Debug, Default)]
pub struct Output {
    pub text: String,
    pub image: Option<Vec<u8>>,
    pub failed: bool,
    pub observation: bool,
    /// Действие подтверждено, разбирать в ответе нечего.
    pub settled: bool,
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
    pub title: String,
    pub detail: String,
    pub danger: Option<&'static str>,
    pub window: bool,
    tool: Tool,
    replaces: bool,
}

impl Question {
    pub fn change(&self) -> Option<(String, &str, &str)> {
        match &self.tool {
            Tool::Edit { path, old, new, .. } => {
                Some((path.display().to_string(), old.as_str(), new.as_str()))
            }
            Tool::Write { path, content } => {
                let note =
                    if self.replaces { " · файл уже есть и будет заменён целиком" } else { "" };
                Some((format!("{}{note}", path.display()), "", content.as_str()))
            }
            _ => None,
        }
    }

    pub fn place(&self) -> &'static str {
        if matches!(self.tool, Tool::Browse(_)) { "Разрешить на этом сайте" } else { "Разрешить в этом окне" }
    }

    pub fn aloud(&self) -> String {
        let what = match &self.tool {
            Tool::Command { .. } => "Нужно выполнить команду, она на экране",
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
    pub project: Option<&'a Project>,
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
    steps: usize,
    bad: usize,
    blank: bool,
    overflow: usize,
    repeats: HashMap<String, usize>,
    errors: HashMap<String, usize>,
    queue: VecDeque<ToolCall>,
    snapshot: Option<String>,
    target: String,
    window: Option<u64>,
    halt: Option<&'static str>,
    watch: watch::Watch,
    last: bool,
    doubt: bool,
    smooth: bool,
    skipped: bool,
    proven: bool,
    thinking: Option<Instant>,
    started: Option<Instant>,
}

pub struct Agent {
    pub host: Host,
    pub state: State,
    pub chat_id: String,
    pub speed: f32,
    computer: Computer,
    browser: Browser,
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
    pub stopped: bool,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Agent {
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            host: Host::new(wake.clone()),
            state: State::Idle,
            chat_id: String::new(),
            speed: 0.,
            computer: Computer::default(),
            browser: Browser::new(crate::paths::browser()),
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
            stopped: false,
            wake,
        }
    }

    pub fn idle(&self) -> bool {
        matches!(self.state, State::Idle)
    }

    pub fn shortcut(&self) -> bool {
        self.computer.shortcut()
    }

    pub fn forget_instructions(&mut self) {
        self.system = None;
        self.warmed = None;
    }

    pub fn begin(&mut self, chat: &mut ChatThread, env: &Env) {
        self.chat_id = chat.id.clone();
        self.stopped = false;
        self.turn = Turn {
            id: uuid::Uuid::new_v4().to_string(),
            started: Some(Instant::now()),
            ..Turn::default()
        };
        pointer::begin(env.settings.pointer && env.settings.mode != Mode::Chat);
        self.summon(chat, env);
        self.generate(chat, env);
    }

    fn summon(&mut self, chat: &mut ChatThread, env: &Env) {
        let Some(last) = chat.messages.last().filter(|m| m.role == Role::User) else { return };
        let Some(skill) = called(env.skills, &last.content) else { return };
        let tool = Tool::Skill { name: skill.name.clone() };
        let call = ToolCall {
            id: uuid::Uuid::new_v4().to_string(),
            name: tools::SKILL.into(),
            arguments: json!({"name":skill.name}).to_string(),
        };
        let mut message = ChatMessage::new(Role::Assistant, "");
        message.calls.push(call.clone());
        chat.push(message);
        self.turn.queue.push_back(call);
        self.record(chat, env, &tool.title(), taught(env.skills, &skill.name), false);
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
        self.skip_rest(chat, env, "Не выполнялось: пользователь дополнил задачу.");
        message.added = true;
        chat.push(message);
        let Turn { id, granted, sites, started, snapshot, target, window, .. } =
            std::mem::take(&mut self.turn);
        self.turn =
            Turn { id, granted, sites, started, snapshot, target, window, ..Turn::default() };
        self.generate(chat, env);
        true
    }

    pub fn tick(&mut self, chat: &mut ChatThread, env: &Env) -> bool {
        let mut changed = false;
        while let Some(signal) = self.host.poll() {
            changed |= !self.idle();
            match signal {
                Signal::Ready => {
                    self.warmed = None;
                    match self.state {
                        State::Waiting if self.crew.is_some() => self.help(chat, env),
                        State::Waiting => self.generate(chat, env),
                        _ => (),
                    }
                }
                Signal::Delta(delta) if self.crew.is_some() => self.overhear(delta),
                Signal::Done(result) if self.crew.is_some() => {
                    self.helper_answered(chat, env, result)
                }
                Signal::Delta(delta) => {
                    self.append(chat, delta);
                    self.interrupt(chat, env);
                }
                Signal::Done(result) => self.answered(chat, env, result),
                Signal::Down(error) if !self.idle() => self.finish(chat, Some(error)),
                Signal::Down(_) => (),
            }
        }
        while let Ok((job, result)) = self.rx.try_recv() {
            if job == self.job && matches!(self.state, State::Working(_)) {
                changed = true;
                let output = result.unwrap_or_else(|e| Output {
                    failed: true,
                    ..Output::text(format!("{e:#}"))
                });
                if self.crew.is_some() {
                    self.errand_done(chat, env, output);
                } else {
                    self.completed(chat, env, output);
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
            self.warm(env);
            self.host.rest(env.settings.auto_stop_minutes);
        }
        changed
    }

    fn append(&mut self, chat: &mut ChatThread, delta: Delta) {
        let State::Thinking { reading, tool } = &mut self.state else { return };
        let Some(last) = chat.messages.last_mut().filter(|m| m.role == Role::Assistant) else {
            return;
        };
        match delta {
            Delta::Reading(part) => *reading = Some(part),
            Delta::Text(text) => {
                *reading = None;
                let text = if last.content.is_empty() { text.trim_start() } else { &text };
                last.content.push_str(text);
            }
            Delta::Thinking(text) => {
                *reading = None;
                last.thinking.push_str(&text);
                let start = self.turn.thinking.get_or_insert_with(Instant::now);
                last.thought = start.elapsed().as_secs_f32().max(0.1);
            }
            Delta::Tool(name) => {
                *reading = None;
                *tool = Some(name);
            }
        }
    }

    fn generate(&mut self, chat: &mut ChatThread, env: &Env) {
        let Some(ready) = self.host.ready().cloned() else {
            if !self.host.running() {
                self.host.start(config(env.settings));
            }
            if let crate::host::Status::Failed(e) = &self.host.status {
                let error = e.clone();
                return self.finish(chat, Some(error));
            }
            self.state = State::Waiting;
            return;
        };
        self.turn.steps += 1;
        if self.turn.steps > MAX_STEPS {
            let note = format!("Сделано {MAX_STEPS} шагов. Напишите «продолжай», если нужно ещё.");
            return self.finish(chat, Some(note));
        }
        self.warm(env);
        let body = self.request(chat, env, &ready);
        chat.push(ChatMessage::new(Role::Assistant, ""));
        self.turn.thinking = None;
        self.state = State::Thinking { reading: None, tool: None };
        pointer::think(true);
        if let Err(e) = self.host.ask(body) {
            self.finish(chat, Some(format!("{e:#}")));
        }
    }

    fn warm(&mut self, env: &Env) {
        let setup = Setup::of(env);
        if self.warmed.as_ref() == Some(&setup) {
            return;
        }
        if let Some(ready) = self.host.ready().cloned() {
            self.warmed = Some(setup);
            let mut chat = ChatThread::blank();
            chat.push(ChatMessage::new(Role::User, "."));
            let mut body = self.request(&mut chat, env, &ready);
            body["max_tokens"] = json!(1);
            self.host.warm(body);
        }
    }

    fn request(&mut self, chat: &mut ChatThread, env: &Env, ready: &Ready) -> Value {
        let settings = env.settings;
        let system = self.system(chat, env, ready.vision);
        let tools = tools::schemas(&Access::of(settings), env.skills);
        let mut body = self.body(chat, env, ready, system, tools);
        let (temperature, top_p) = match settings.fantasy {
            Level::Low => (0.3, 0.9),
            Level::Usual => (0.6, 0.95),
            Level::High => (1., 0.95),
        };
        body["temperature"] = json!(temperature);
        body["top_p"] = json!(top_p);
        let doubt = std::mem::take(&mut self.turn.doubt);
        body["chat_template_kwargs"] = json!({"enable_thinking": settings.think || doubt});
        if self.turn.last {
            body["tool_choice"] = json!("none");
        }
        if doubt && !settings.think {
            body["thinking_budget_tokens"] = json!(DOUBT_THOUGHTS);
        } else if settings.think {
            let answer = body["max_tokens"].as_u64().unwrap_or(0) as usize;
            let (budget, step) = match settings.depth {
                Level::Low => ((answer / 2).min(600), STEP_THOUGHTS / 2),
                Level::Usual => (answer / 2, STEP_THOUGHTS),
                Level::High => (answer * 3 / 4, STEP_THOUGHTS * 8),
            };
            let budget = if self.turn.smooth { budget.min(step) } else { budget };
            let bearable = self.bearable(settings.depth, ready).unwrap_or(budget);
            body["thinking_budget_tokens"] = json!(budget.min(bearable));
        }
        body
    }

    /// Сколько токенов раздумий не заставят ждать. Медленный компьютер думает короче, а не дольше.
    fn bearable(&self, depth: Level, ready: &Ready) -> Option<usize> {
        let slow = !ready.gpu || ready.spills.is_some();
        let pace = Some(self.speed).filter(|speed| *speed > 0.).or(ready.pace);
        let pace = pace.or(slow.then_some(SLOW_PACE))?;
        let seconds = match (depth, self.turn.steps) {
            (Level::High, _) => return None,
            (Level::Low, _) if self.turn.smooth => 3.,
            (Level::Usual, _) if self.turn.smooth => 5.,
            (Level::Low, 0..=1) => 15.,
            (Level::Low, _) => 8.,
            (Level::Usual, 0..=1) => 60.,
            (Level::Usual, _) => 20.,
        };
        let least = if self.turn.smooth { LEAST_STEP } else { LEAST_THOUGHTS };
        Some(((pace * seconds) as usize).max(least))
    }

    fn body(
        &mut self,
        chat: &mut ChatThread,
        env: &Env,
        ready: &Ready,
        system: String,
        tools: Vec<Value>,
    ) -> Value {
        let fixed = system.chars().count() + context::measure(&json!(tools));
        let reserve = (ready.ctx / 4).clamp(1024, 8192);
        let room = ((ready.ctx - reserve) as f32 * self.ratio) as usize;
        let limit = room.saturating_sub(fixed).max(1500);
        let mut window = chat.window;
        window.fit(chat, limit);
        chat.window = window;
        let mut messages = vec![json!({"role":"system","content":system})];
        messages.extend(window.render(chat, limit * 2 / 3, &mut |name| {
            let path = env.store.image_path(name).filter(|_| ready.vision)?;
            Some(crate::images::data_url(&std::fs::read(path).ok()?))
        }));
        self.sent = fixed + messages[1..].iter().map(context::measure).sum::<usize>();
        let left = ready.ctx.saturating_sub((self.sent as f32 / self.ratio) as usize + 64);
        json!({
            "messages": messages,
            "tools": tools,
            "stream": true,
            "return_progress": true,
            "cache_prompt": true,
            "max_tokens": left.clamp(reserve, (ready.ctx / 2).max(reserve)),
            "top_k": 20,
        })
    }

    fn shrink(&mut self, prompt: usize) {
        let real = self.sent as f32 / prompt.max(1) as f32;
        self.ratio = (real * 0.9).min(self.ratio * 0.8).max(0.3);
    }

    fn learn(&mut self, reply: &Reply) {
        if reply.prompt_tokens > 300 {
            self.ratio = (self.sent as f32 / reply.prompt_tokens as f32 * 0.95).clamp(0.3, 6.);
        }
        if reply.tokens_per_second > 0. {
            self.speed = reply.tokens_per_second;
        }
    }

    fn system(&mut self, chat: &ChatThread, env: &Env, vision: bool) -> String {
        let key = Key { chat: chat.id.clone(), vision, setup: Setup::of(env) };
        if let Some((_, text)) = self.system.as_ref().filter(|(k, _)| *k == key) {
            return text.clone();
        }
        let text = instructions(&key.setup, vision, &env.store.read_memory());
        self.system = Some((key, text.clone()));
        text
    }

    fn answered(&mut self, chat: &mut ChatThread, env: &Env, result: Result<Reply, Failure>) {
        if !matches!(self.state, State::Thinking { .. }) {
            return;
        }
        let mut reply = match result {
            Ok(reply) => reply,
            Err(Failure::Overflow { prompt, .. }) if self.turn.overflow < 4 => {
                self.turn.overflow += 1;
                chat.messages.pop();
                self.shrink(prompt);
                return self.generate(chat, env);
            }
            Err(Failure::Overflow { .. }) => {
                let note = "Сообщение не помещается в память модели. Сократите его или увеличьте контекст в настройках.";
                return self.finish(chat, Some(note.into()));
            }
            Err(Failure::Stopped) => return self.finish(chat, None),
            Err(Failure::Other(error)) => return self.finish(chat, Some(error)),
        };
        self.learn(&reply);
        for call in &mut reply.calls {
            if let Some(fixed) = names::restore(&chat.messages, &call.arguments) {
                call.arguments = fixed;
            }
        }
        let Some(last) = chat.messages.last_mut() else { return };
        if self.turn.last {
            reply.calls.clear();
            let end = last.content.find("<tool_call>").unwrap_or(last.content.len());
            last.content.truncate(end);
            if last.content.trim().is_empty() {
                let note = "Помощник ходил по кругу и остановлен. Уточните задачу или выберите модель сильнее.";
                return self.finish(chat, Some(note.into()));
            }
        }
        last.content.truncate(last.content.trim_end().len());
        if !reply.calls.is_empty() {
            last.calls = reply.calls.clone();
            self.turn.queue = reply.calls.into();
            self.turn.halt = None;
            self.turn.skipped = false;
            return self.next(chat, env);
        }
        last.took = self.turn.started.map_or(0., |start| start.elapsed().as_secs_f32());
        last.speed = reply.tokens_per_second;
        if reply.finish == Finish::Length {
            let note = "Ответ не поместился целиком. Напишите «продолжай».";
            return self.finish(chat, Some(note.into()));
        }
        if last.content.is_empty() {
            if !self.turn.blank {
                self.turn.blank = true;
                chat.messages.pop();
                return self.generate(chat, env);
            }
            return self.finish(chat, Some("Модель вернула пустой ответ. Попробуйте ещё раз.".into()));
        }
        self.finish(chat, None);
    }

    fn next(&mut self, chat: &mut ChatThread, env: &Env) {
        if self.heed(chat, env) {
            return;
        }
        let places = Places::new(env.workspace(), env.settings.picture_folder());
        let vision = self.host.ready().is_some_and(|r| r.vision);
        let mode = env.settings.mode;
        while let Some(call) = self.turn.queue.front().cloned() {
            let parsed = tools::parse(&call, &places.workspace, vision).and_then(|tool| {
                let looks = matches!(tool, Tool::Search { .. } | Tool::Page { .. });
                let online = looks || matches!(tool, Tool::Play { .. });
                anyhow::ensure!(
                    env.settings.web || !online,
                    "Поиск в интернете выключен пользователем"
                );
                let talk = looks
                    || matches!(
                        tool,
                        Tool::Remember { .. } | Tool::Helpers { .. } | Tool::Skill { .. }
                    );
                anyhow::ensure!(
                    mode != Mode::Chat || talk,
                    "Доступ к компьютеру выключен пользователем"
                );
                anyhow::ensure!(
                    env.settings.windows || !matches!(
                            tool,
                            Tool::Desktop(_) | Tool::Open { .. } | Tool::Window { .. }
                        ),
                    "Управление окнами выключено в настройках"
                );
                anyhow::ensure!(
                    env.settings.browser || !matches!(tool, Tool::Browse(_)),
                    "Браузер выключен в настройках"
                );
                anyhow::ensure!(
                    env.settings.helpers > 0 || !matches!(tool, Tool::Helpers { .. }),
                    "Помощники выключены в настройках"
                );
                anyhow::ensure!(
                    !tool.pries() || policy::invited(&chat.messages),
                    PRIVATE
                );
                anyhow::ensure!(
                    !tool.logins(),
                    "{LOGINS}. {}",
                    if env.settings.browser {
                        "Страницы, где нужен вход, открывай через browser"
                    } else {
                        "Открой страницу в обычном браузере через open_site и работай в его окне через look, click и type_text"
                    }
                );
                Ok(tool)
            });
            let tool = match parsed {
                Ok(tool) => tool,
                Err(e) => {
                    self.turn.halt = Some(FAILED);
                    self.turn.bad += 1;
                    let output = Output { failed: true, ..Output::text(format!("{e:#}")) };
                    self.record(chat, env, &call.name, output, false);
                    if self.turn.bad >= 5 {
                        let note = "Модель несколько раз ошиблась в вызове инструмента. Попробуйте сформулировать задачу иначе или выбрать модель сильнее.";
                        return self.finish(chat, Some(note.into()));
                    }
                    continue;
                }
            };
            let acts = match &tool {
                Tool::Desktop(action) => !action.read_only(),
                Tool::Browse(request) => request.action.touches(),
                _ => false,
            };
            if let Some(why) = self.turn.halt.filter(|_| acts) {
                self.turn.skipped = true;
                self.record(chat, env, &tool.title(), Output::text(why.into()), true);
                continue;
            }
            let risk = match &tool {
                Tool::Page { url, .. } if given(&chat.messages, url) => Risk::Free,
                Tool::Site { url }
                | Tool::Browse(browser::Request { action: browser::Action::Open { url }, .. })
                    if !browser::local(url) && given(&chat.messages, url) =>
                {
                    Risk::Free
                }
                tool => tool.risk(&places),
            };
            let ask = match risk {
                Risk::Danger(why) => Some(Some(why)),
                Risk::Ask if mode != Mode::Auto && !self.turn.granted => Some(None),
                _ => None,
            };
            return match (ask, tool) {
                (Some(None), Tool::Desktop(action)) => {
                    self.control(chat, env, action, Approval::Check)
                }
                (Some(danger), tool) => self.ask(tool, danger, false),
                (None, tool) => self.run(chat, env, tool),
            };
        }
        self.generate(chat, env);
    }

    fn ask(&mut self, tool: Tool, danger: Option<&'static str>, window: bool) {
        pointer::think(false);
        self.state = State::Asking(Question {
            title: tool.title(),
            detail: tool.detail(),
            danger,
            window,
            replaces: matches!(&tool, Tool::Write { path, .. } if path.exists()),
            tool,
        });
    }

    pub fn decide(&mut self, chat: &mut ChatThread, env: &Env, decision: Decision) {
        let State::Asking(question) = std::mem::take(&mut self.state) else { return };
        match (decision, question.tool) {
            (Decision::Deny, tool) => {
                let output = Output::text("Пользователь отклонил это действие.".into());
                self.record(chat, env, &tool.title(), output, true);
                self.skip_rest(chat, env, "Не выполнялось.");
                self.finish(chat, None);
            }
            (Decision::More, Tool::Desktop(action)) if question.window => {
                self.control(chat, env, action, Approval::GrantWindow)
            }
            (Decision::More, Tool::Browse(request)) if question.window => {
                self.turn.sites.extend(request.aim.as_ref().map(|aim| aim.site.clone()));
                self.browse(chat, env, request);
            }
            (decision, tool) => {
                if decision == Decision::More && question.danger.is_none() {
                    self.turn.granted = true;
                }
                self.run(chat, env, tool)
            }
        }
    }

    fn run(&mut self, chat: &mut ChatThread, env: &Env, tool: Tool) {
        if let Tool::Desktop(action) = tool {
            let input = action.needs_confirmation() || action.advanced();
            let approval = if input { Approval::Once } else { Approval::Ordinary };
            return self.control(chat, env, action, approval);
        }
        if let Tool::Browse(request) = tool {
            return self.browse(chat, env, request);
        }
        self.turn.smooth = false;
        if let Tool::Helpers { tasks } = &tool {
            return self.gather(chat, env, tasks);
        }
        if let Tool::Skill { name } = &tool {
            self.state = State::Working(tool.title());
            return self.completed(chat, env, taught(env.skills, name));
        }
        if matches!(tool, Tool::Open { .. }) {
            self.turn.window = None;
            self.turn.halt = Some("Не выполнялось. Программа открывается, вызови look.");
        }
        if matches!(tool, Tool::Site { .. }) {
            self.turn.window = None;
        }
        self.state = State::Working(tool.title());
        let vision = self.host.ready().is_some_and(|r| r.vision);
        self.launch(env, tool, vision);
    }

    fn launch(&mut self, env: &Env, tool: Tool, vision: bool) {
        self.job += 1;
        self.cancel = Arc::default();
        let (tx, job, cancel, wake) =
            (self.tx.clone(), self.job, self.cancel.clone(), self.wake.clone());
        let memory = env.store.memory_path();
        thread::spawn(move || {
            let work = std::panic::AssertUnwindSafe(|| tool.run(&memory, vision, &cancel));
            let result = std::panic::catch_unwind(work)
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Внутренняя ошибка инструмента")));
            let _ = tx.send((job, result));
            wake();
        });
    }

    fn control(
        &mut self,
        chat: &mut ChatThread,
        env: &Env,
        mut action: DesktopAction,
        approval: Approval,
    ) {
        if let Err(e) = action.aim(self.turn.window) {
            self.state = State::Working(Tool::Desktop(action).title());
            let output = Output { failed: true, ..Output::text(format!("{e:#}")) };
            return self.completed(chat, env, output);
        }
        action.bind_observation(self.turn.snapshot.as_deref());
        if self.turn.target.starts_with("soffice.bin") {
            action.prefer_foreground_for_calc();
        }
        self.state = State::Working(Tool::Desktop(action.clone()).title());
        self.pending_action = Some(action.clone());
        let request = computer::Request { action, approval, task: self.turn.id.clone() };
        if let Err(e) = self.computer.submit(request, self.wake.clone()) {
            let output = Output { failed: true, ..Output::text(format!("{e:#}")) };
            self.completed(chat, env, output);
        }
    }

    fn desktop(&mut self, chat: &mut ChatThread, env: &Env, event: computer::Event) {
        if !matches!(self.state, State::Working(_)) {
            return;
        }
        let Some(action) = self.pending_action.take() else { return };
        match event {
            computer::Event::NeedsConsent(consent) => {
                self.ask(Tool::Desktop(action), None, consent == Consent::OfferWindow)
            }
            computer::Event::Failed(e) => {
                self.turn.snapshot = None;
                let output = Output { failed: true, ..Output::text(e) };
                self.completed(chat, env, output);
            }
            computer::Event::Done(seen) => {
                let output = self.observed(env, &action, seen);
                self.completed(chat, env, output);
            }
        }
    }

    fn browse(&mut self, chat: &mut ChatThread, env: &Env, request: browser::Request) {
        self.state = State::Working(Tool::Browse(request.clone()).title());
        self.visit = Some(request.clone());
        if let Err(e) = self.browser.submit(request, self.wake.clone()) {
            let output = Output { failed: true, ..Output::text(format!("{e:#}")) };
            self.completed(chat, env, output);
        }
    }

    fn visited(&mut self, chat: &mut ChatThread, env: &Env, event: browser::Event) {
        if !matches!(self.state, State::Working(_)) {
            return;
        }
        let Some(request) = self.visit.take() else { return };
        let output = match event {
            browser::Event::Aimed(aim) if aim.robot => {
                Output { failed: true, ..Output::text(ROBOT.into()) }
            }
            browser::Event::Aimed(aim) => {
                let trusted = env.settings.mode == Mode::Auto
                    || self.turn.granted
                    || self.turn.sites.contains(&aim.site);
                let risk = policy::touch(&request.action, &aim);
                let request = browser::Request { aim: Some(aim), ..request };
                return match risk {
                    Risk::Danger(why) => self.ask(Tool::Browse(request), Some(why), false),
                    Risk::Ask if !trusted => self.ask(Tool::Browse(request), None, true),
                    _ => self.browse(chat, env, request),
                };
            }
            browser::Event::Failed(e) => {
                let observation = e.contains("<page>");
                Output { failed: true, observation, ..Output::text(e) }
            }
            browser::Event::Done(seen) => {
                self.turn.smooth = seen.changed;
                if seen.moved {
                    self.turn.halt = Some("Не выполнялось. Сначала посмотри, что стало со страницей.");
                }
                Output { observation: seen.full, ..Output::text(seen.text) }
            }
        };
        self.completed(chat, env, output);
    }

    fn observed(&mut self, env: &Env, action: &DesktopAction, seen: Observation) -> Output {
        let mut text = seen.text;
        if seen.files {
            let example = Places::new(env.workspace(), "").workspace.join("имя.txt");
            text.push_str(&format!(
                "\nЗдесь выбирают файл. Введи сразу полный путь через type_text с enter=true, например {}",
                example.display()
            ));
        }
        if seen.moved || action.leads_elsewhere() {
            self.turn.halt = Some("Не выполнялось. Сначала посмотри, что стало с окном.");
        } else if !seen.verified && matches!(action, DesktopAction::TypeText { .. }) {
            self.turn.halt = Some("Не выполнялось. Сначала проверь, появился ли текст.");
        }
        self.turn.smooth = seen.verified;
        let whole_screen = matches!(action, DesktopAction::Screenshot { window_id: None });
        let image = seen.image.and_then(|bytes| {
            // По точкам снимка окна модель кликает, его размер менять нельзя.
            if whole_screen { crate::images::shrink(&bytes).ok() } else { Some(bytes) }
        });
        if seen.window.is_some() || !action.read_only() {
            self.turn.snapshot = seen.snapshot_id;
            self.turn.window = seen.window;
            self.turn.target = seen.target;
        }
        let observation = seen.full || image.is_some();
        Output { text, image, observation, ..Output::default() }
    }

    fn completed(&mut self, chat: &mut ChatThread, env: &Env, mut output: Output) {
        let title = match &self.state {
            State::Working(title) => title.clone(),
            _ => String::new(),
        };
        let said = output.text.clone();
        let mut stuck = None;
        if output.failed {
            self.turn.halt = Some(FAILED);
            self.turn.smooth = false;
            let count = self.turn.errors.entry(said.clone()).or_default();
            *count += 1;
            if *count >= 8 {
                let error = crate::text::clip(&said, 200);
                stuck = Some(format!("Мешает одна и та же ошибка: {error}"));
            } else if *count >= 3 {
                output.text.push_str(
                    "\n[Эта ошибка повторяется. Такой способ сейчас не работает: сделай иначе или объясни пользователю, что мешает]",
                );
            }
        } else {
            self.turn.errors.clear();
            self.turn.smooth |= output.settled && !self.turn.skipped;
        }
        self.reassure(&mut output);
        if let Some(call) = self.turn.queue.front() {
            let key = format!("{}\0{}\0{said}", call.name, call.arguments);
            let count = self.turn.repeats.entry(key).or_default();
            *count += 1;
            match *count {
                3 | 4 => output.text.push_str(
                    "\n[Этот вызов уже давал тот же результат. Попробуй другой способ или спроси пользователя]",
                ),
                5.. => {
                    self.record(chat, env, &title, output, false);
                    self.skip_rest(chat, env, "Не выполнялось.");
                    let note = "Модель повторяет одно и то же действие. Уточните задачу.";
                    return self.finish(chat, Some(note.into()));
                }
                _ => (),
            }
        }
        if !output.failed {
            self.turn.bad = 0;
        }
        self.advise(chat, &said, &mut output);
        self.record(chat, env, &title, output, false);
        if self.turn.last {
            self.skip_rest(chat, env, "Не выполнялось.");
        }
        if stuck.is_some() {
            self.skip_rest(chat, env, "Не выполнялось.");
            return self.finish(chat, stuck);
        }
        self.next(chat, env);
    }

    /// Осмотр сразу после подтверждённого действия — лишняя проверка, долго думать над ней незачем.
    fn reassure(&mut self, output: &mut Output) {
        let checks = self.turn.queue.front().is_some_and(|call| {
            let page = call.name == "browser" && call.arguments.contains("\"look\"");
            page || ["look", "list_windows"].contains(&call.name.as_str())
        });
        if checks && self.turn.proven && !output.failed {
            self.turn.smooth = true;
            output.text.push_str(
                "\n[Прошлое действие уже подтверждено. Если задача выполнена, сразу ответь. Если нет, делай следующий шаг.]",
            );
        }
        self.turn.proven = self.turn.smooth && !checks;
    }

    fn advise(&mut self, chat: &ChatThread, said: &str, output: &mut Output) {
        const LOOKS: [&str; 10] = [
            "run_command", "read_file", "list_files", "web_search", "open_page", "look",
            "list_windows", "focus_window", tools::HELPERS, tools::SKILL,
        ];
        let Some(call) = self.turn.queue.front().filter(|_| !output.failed) else { return };
        let changed = !LOOKS.contains(&call.name.as_str())
            && (self.turn.smooth || !tools::INPUTS.contains(&call.name.as_str()));
        let advice = self.turn.watch.step(call, said, changed);
        if advice == Advice::Go {
            return;
        }
        let goal = context::goal(&chat.messages);
        self.turn.doubt = true;
        output.text.push_str(&match advice {
            Advice::Check => format!(
                "\n[Уже много шагов подряд ты только смотришь. Задача пользователя: {goal}. Если ответ уже есть, дай его. Если этот способ к нему не ведёт, выбери другой.]"
            ),
            Advice::Warn => format!(
                "\n[Нового в результатах нет уже несколько шагов. Не повторяй этот способ с другими словами. Задача пользователя: {goal}. Реши, чего именно не хватает, и сделай иначе или скажи, что мешает.]"
            ),
            _ => {
                self.turn.last = true;
                format!(
                    "\n[Инструменты отключены: последние шаги не приближают к цели. Задача пользователя: {goal}. Напиши ему, что получилось, что нет и почему, и предложи, как продолжить. Не говори «готово», если это не так.]"
                )
            }
        });
    }

    fn record(&mut self, chat: &mut ChatThread, env: &Env, title: &str, out: Output, denied: bool) {
        let Some(call) = self.turn.queue.pop_front() else { return };
        let mut message = ChatMessage::new(Role::Tool, out.text);
        let vision = self.host.ready().is_some_and(|r| r.vision);
        if let Some(bytes) = out.image.filter(|_| vision)
            && let Ok(name) = env.store.save_image(&bytes)
        {
            message.images.push(name);
        }
        message.tool = Some(ToolResult {
            call_id: call.id,
            title: title.to_owned(),
            outcome: match (denied, out.failed) {
                (true, _) => Outcome::Denied,
                (_, true) => Outcome::Failed,
                _ => Outcome::Ok,
            },
            observation: out.observation,
        });
        chat.push(message);
    }

    fn skip_rest(&mut self, chat: &mut ChatThread, env: &Env, why: &str) {
        while let Some(call) = self.turn.queue.front().cloned() {
            self.record(chat, env, &call.name, Output::text(why.into()), true);
        }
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
        self.state = State::Idle;
        self.turn = Turn::default();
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

fn given(messages: &[ChatMessage], url: &str) -> bool {
    let retold = |m: &ChatMessage| {
        let id = m.tool.as_ref().map(|t| &t.call_id);
        let mut calls = messages.iter().flat_map(|m| &m.calls);
        id.is_some() && calls.any(|c| c.name == tools::HELPERS && Some(&c.id) == id)
    };
    let sources = messages.iter().filter(|m| matches!(m.role, Role::User | Role::Tool));
    sources.rev().any(|m| crate::web::mentioned(url, &m.content) && !retold(m))
}

#[cfg(test)]
mod tests;
