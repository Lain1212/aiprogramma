//! Серверы MCP: чужие программы, которые дают помощнику новые инструменты, например Unity.
//! Сервер запускается при первом вызове и отдыхает, когда не нужен. Ни об окне, ни о модели здесь не знают.
mod answer;
mod book;
mod client;
mod config;
#[cfg(test)]
pub mod fixture;
mod http;
mod line;
mod offer;
mod program;
pub mod schema;
mod stdio;
#[cfg(test)]
mod tests;
pub mod wire;

pub use answer::Answer;
pub use offer::{FIND, Foreign, Offer, USE};

use anyhow::{Context, Result, anyhow, bail, ensure};
use book::{Book, Grant, Known};
use client::{Client, Era, broken, explain};
use config::Config;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError, TryLockError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

/// Через сколько без дела сервер выключается.
const REST: Duration = Duration::from_secs(10 * 60);
/// Как часто проверять, не запустили ли программу, которой принадлежит адрес.
const RETRY: Duration = Duration::from_secs(60);
const TICK: Duration = Duration::from_millis(20);

/// Серверы, найденные в плагине. Чужой код, поэтому выключены, пока пользователь не решит иначе.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// Папка плагина и его имя.
    pub plugin: String,
    pub title: String,
    pub root: PathBuf,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    Off,
    /// Включён, но список инструментов ещё не получен.
    Waiting,
    Connecting,
    Ready,
    Failed(String),
}

/// Всё о сервере для страницы настроек.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub name: String,
    /// Название плагина, из которого сервер.
    pub plugin: Option<String>,
    pub on: bool,
    pub trusted: bool,
    pub stage: Stage,
    /// Полная команда или адрес. Ключи скрыты.
    pub command: String,
    /// Имя, описание, включён ли.
    pub tools: Vec<(String, String, bool)>,
}

#[derive(Clone)]
struct Origin {
    /// Плагин и имя сервера в нём.
    key: String,
    title: String,
    root: PathBuf,
}

struct Server {
    config: Config,
    origin: Option<Origin>,
    print: String,
    error: Option<String>,
    busy: bool,
    tried: Option<Instant>,
    line: Arc<Line>,
}

/// Живое соединение. Замок держит тот, кто сейчас говорит с сервером.
#[derive(Default)]
struct Line {
    live: Mutex<Option<Live>>,
    /// Список инструментов мог измениться.
    changed: Arc<AtomicBool>,
    /// Сервер убрали или выключили, начатое пора бросить.
    over: AtomicBool,
}

struct Live {
    client: Client,
    used: Instant,
    /// Настройки с настоящими значениями: по ним видно, что в ответах нужно скрыть.
    config: Config,
}

#[derive(Default)]
struct Shelf {
    book: Book,
    known: BTreeMap<String, Known>,
    found: Vec<Found>,
    servers: BTreeMap<String, Server>,
    views: Arc<Vec<View>>,
    offer: Arc<Offer>,
}

#[derive(Clone)]
pub struct Servers {
    shelf: Arc<Mutex<Shelf>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

/// Всё, что нужно для разговора, чтобы не держать общий замок.
struct Task {
    config: Config,
    root: Option<PathBuf>,
    print: String,
    era: Option<Era>,
    line: Arc<Line>,
}

impl Servers {
    pub fn open(data: &Path, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let book = Book::open(data);
        let known = book.recall();
        let mut shelf = Shelf { book, known, ..Shelf::default() };
        shelf.sort();
        Self { shelf: Arc::new(Mutex::new(shelf)), wake }
    }

    fn shelf(&self) -> MutexGuard<'_, Shelf> {
        self.shelf.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn list(&self) -> Arc<Vec<View>> {
        self.shelf().views.clone()
    }

    /// Почему не читается сам файл настроек.
    pub fn trouble(&self) -> Option<String> {
        self.shelf().book.broken.clone()
    }

    pub fn offer(&self) -> Arc<Offer> {
        self.shelf().offer.clone()
    }

    /// Работает ли сервер без вопросов.
    pub fn trusted(&self, name: &str) -> bool {
        self.shelf().servers.get(name).is_some_and(|server| server.config.trusted)
    }

    /// Добавляет сервер из куска настроек, адреса или команды и сразу пробует подключиться.
    pub fn add(&self, text: &str) -> Result<()> {
        let new = config::parse(text)?;
        let names: Vec<_> = new.keys().cloned().collect();
        self.change(|shelf| {
            for (name, mut config) in new {
                // Доверие — решение пользователя, а не того, кто написал инструкцию.
                config.trusted = false;
                if let Some(old) = shelf.book.own.get(&name).filter(|old| old.print() == config.print()) {
                    config.trusted = old.trusted;
                    config.off.extend(old.off.iter().cloned());
                }
                shelf.book.own.insert(name, config);
            }
            Ok(())
        })?;
        for name in &names {
            self.restart(name);
        }
        Ok(())
    }

    pub fn switch(&self, name: &str, on: bool) -> Result<()> {
        self.edit(name, |choice| *choice.on = on)?;
        if on {
            self.restart(name);
        }
        Ok(())
    }

    /// Разрешает серверу работать без вопросов.
    pub fn trust(&self, name: &str, on: bool) -> Result<()> {
        self.edit(name, |choice| *choice.trusted = on)
    }

    pub fn allow(&self, name: &str, tool: &str, on: bool) -> Result<()> {
        self.edit(name, |choice| {
            if on { choice.off.remove(tool) } else { choice.off.insert(tool.to_owned()) };
        })
    }

    /// Убирает свой сервер. Серверы плагинов уходят вместе с плагином.
    pub fn remove(&self, name: &str) -> Result<()> {
        self.change(|shelf| {
            shelf.book.own.remove(name).map(drop).context("Этот сервер принадлежит плагину: уберите плагин")
        })
    }

    pub fn offered(&self, found: Vec<Found>) {
        let mut shelf = self.shelf();
        if shelf.found != found {
            shelf.found = found;
            shelf.sort();
        }
    }

    /// Закрывает соединение и знакомится заново.
    pub fn restart(&self, name: &str) {
        let mut shelf = self.shelf();
        let Some(server) = shelf.servers.get_mut(name) else { return };
        retire(std::mem::take(&mut server.line));
        (server.busy, server.error) = (false, None);
        drop(shelf);
        self.check(name);
    }

    fn change(&self, act: impl FnOnce(&mut Shelf) -> Result<()>) -> Result<()> {
        let mut shelf = self.shelf();
        if shelf.book.reread() {
            shelf.sort();
        }
        shelf.book.whole()?;
        act(&mut shelf)?;
        let saved = shelf.book.save();
        shelf.sort();
        saved
    }

    fn edit(&self, name: &str, act: impl FnOnce(Choice)) -> Result<()> {
        self.change(|shelf| {
            let server = shelf.servers.get(name).context("Этого сервера уже нет")?;
            let Some(origin) = &server.origin else {
                let config = shelf.book.own.get_mut(name).context("Этого сервера уже нет")?;
                let Config { on, trusted, off, .. } = config;
                act(Choice { on, trusted, off });
                return Ok(());
            };
            let grant = shelf.book.grants.entry(origin.key.clone()).or_default();
            if grant.print != server.print {
                *grant = Grant { print: server.print.clone(), ..Grant::default() };
            }
            act(Choice { on: &mut grant.on, trusted: &mut grant.trusted, off: &mut grant.off });
            Ok(())
        })
    }

    /// Забота между задачами: свежий список инструментов, отдых ненужных серверов, правки файла.
    pub fn tend(&self) {
        let mut due = Vec::new();
        let mut shelf = self.shelf();
        if shelf.book.reread() {
            shelf.sort();
        }
        for (name, server) in shelf.servers.iter().filter(|(_, server)| server.config.on && !server.busy) {
            let known = shelf.known.contains_key(&server.print);
            let again = !server.config.url.is_empty() && server.tried.is_some_and(|at| at.elapsed() > RETRY);
            let Ok(mut live) = server.line.live.try_lock() else { continue };
            let changed = live.is_some() && server.line.changed.load(Ordering::Acquire);
            if changed || !known && (server.tried.is_none() || again) {
                due.push(name.clone());
            } else if live.as_ref().is_some_and(|live| live.used.elapsed() > REST) {
                let tired = live.take();
                thread::spawn(move || drop(tired));
            }
        }
        drop(shelf);
        for name in due {
            self.check(&name);
        }
    }

    fn task(&self, name: &str) -> Result<Task> {
        let shelf = self.shelf();
        let server = shelf.servers.get(name).with_context(|| format!("Сервера {name} нет"))?;
        ensure!(server.config.on, "Сервер {name} выключен в настройках");
        Ok(Task {
            config: server.config.clone(),
            root: server.origin.as_ref().map(|origin| origin.root.clone()),
            print: server.print.clone(),
            era: shelf.known.get(&server.print).map(|known| known.era),
            line: server.line.clone(),
        })
    }

    /// Знакомится с сервером в фоне и запоминает его инструменты.
    fn check(&self, name: &str) {
        let Ok(task) = self.task(name) else { return };
        self.mark(name, &task, |server| {
            (server.busy, server.tried) = (true, Some(Instant::now()));
        });
        let (own, name) = (self.clone(), name.to_owned());
        thread::spawn(move || {
            let learned = task.learn(&task.line.over);
            own.learned(&name, &task, learned);
            (own.wake)();
        });
    }

    fn learned(&self, name: &str, task: &Task, learned: Result<Known>) {
        let mut shelf = self.shelf();
        let error = match learned {
            Ok(known) => {
                if shelf.known.get(&task.print) != Some(&known) {
                    shelf.known.insert(task.print.clone(), known);
                    let used: BTreeSet<_> = shelf.servers.values().map(|server| server.print.clone()).collect();
                    shelf.known.retain(|print, _| used.contains(print));
                    shelf.book.remember(&shelf.known);
                }
                None
            }
            Err(e) => Some(format!("{e:#}")),
        };
        drop(shelf);
        self.mark(name, task, |server| (server.busy, server.error) = (false, error));
    }

    /// Меняет состояние, если сервер всё ещё тот же.
    fn mark(&self, name: &str, task: &Task, act: impl FnOnce(&mut Server)) {
        let mut shelf = self.shelf();
        if let Some(server) = shelf.servers.get_mut(name).filter(|server| Arc::ptr_eq(&server.line, &task.line)) {
            act(server);
        }
        shelf.show();
    }

    /// Спрашивает список заново у тех, кто уже работает: после вызова он мог измениться.
    pub fn renew(&self, cancel: &AtomicBool) {
        let names: Vec<_> = self.shelf().servers.keys().cloned().collect();
        for name in names {
            let Ok(task) = self.task(&name) else { continue };
            let live = task.line.live.try_lock().is_ok_and(|live| live.is_some());
            if live && task.line.changed.load(Ordering::Acquire) {
                let learned = task.learn(cancel);
                self.learned(&name, &task, learned);
            }
        }
    }

    pub fn call(&self, tool: &Foreign, args: &Value, cancel: &AtomicBool) -> Result<Answer> {
        let task = self.task(&tool.server)?;
        let raw = {
            let shelf = self.shelf();
            let server = shelf.servers.get(&tool.server);
            let off = server.is_some_and(|server| server.config.off.contains(&tool.tool));
            ensure!(!off, "Инструмент {} выключен в настройках", tool.tool);
            let known = shelf.known.get(&task.print).map_or(&[][..], |known| known.tools.as_slice());
            known.iter().find(|raw| raw["name"] == tool.tool.as_str()).cloned()
        };
        let raw = raw.with_context(|| format!("У сервера {} больше нет инструмента {}", tool.server, tool.tool))?;
        let result = task.call(&raw, args, cancel);
        task.line.changed.store(true, Ordering::Release);
        let error = result.as_ref().err().filter(|_| !cancel.load(Ordering::Acquire)).map(|e| format!("{e:#}"));
        let dead = task.line.live.try_lock().is_ok_and(|live| live.is_none());
        self.mark(&tool.server, &task, |server| server.error = error.filter(|_| dead));
        result
    }
}

/// Решения пользователя о сервере, своём или из плагина.
struct Choice<'a> {
    on: &'a mut bool,
    trusted: &'a mut bool,
    off: &'a mut BTreeSet<String>,
}

impl Task {
    fn lock(&self, cancel: &AtomicBool) -> Result<MutexGuard<'_, Option<Live>>> {
        loop {
            match self.line.live.try_lock() {
                Ok(live) => return Ok(live),
                Err(TryLockError::Poisoned(live)) => return Ok(live.into_inner()),
                Err(TryLockError::WouldBlock) => (),
            }
            ensure!(!cancel.load(Ordering::Acquire), "Остановлено пользователем");
            thread::sleep(TICK);
        }
    }

    /// Соединение с сервером. Если его нет или сервер упал, запускает заново.
    fn reach<'a>(&self, live: &'a mut Option<Live>, cancel: &AtomicBool) -> Result<&'a mut Live> {
        if live.as_mut().is_some_and(|live| !live.client.alive()) {
            *live = None;
        }
        if live.is_none() {
            let config = self.config.ready(self.root.as_deref())?;
            let client = Client::connect(&config, self.era, self.line.changed.clone(), cancel)
                .map_err(|e| anyhow!(config.hide(&format!("{e:#}"))))?;
            *live = Some(Live { client, used: Instant::now(), config });
        }
        let live = live.as_mut().context("Сервер не запустился")?;
        live.used = Instant::now();
        Ok(live)
    }

    fn learn(&self, cancel: &AtomicBool) -> Result<Known> {
        let mut line = self.lock(cancel)?;
        let live = self.reach(&mut line, cancel)?;
        self.line.changed.store(false, Ordering::Release);
        match live.client.tools(cancel) {
            Ok(tools) => Ok(Known { era: live.client.era, tools }),
            Err(fault) => {
                let why = live.config.hide(&explain(&fault));
                *line = None;
                bail!(why)
            }
        }
    }

    fn call(&self, tool: &Value, args: &Value, cancel: &AtomicBool) -> Result<Answer> {
        let mut line = self.lock(cancel)?;
        let live = self.reach(&mut line, cancel)?;
        let result = live.client.call(tool, args, cancel);
        live.used = Instant::now();
        match result {
            Ok(result) => {
                let answer = answer::read(&result);
                Ok(Answer { text: live.config.hide(&answer.text), ..answer })
            }
            Err(fault) if broken(&fault) => {
                let why = live.config.hide(&format!("{}{}", explain(&fault), live.client.last_words()));
                *line = None;
                bail!(why)
            }
            Err(fault) => bail!(live.config.hide(&explain(&fault))),
        }
    }
}

/// Прощание с сервером занимает до двух секунд, ждать его незачем.
fn retire(line: Arc<Line>) {
    line.over.store(true, Ordering::Release);
    thread::spawn(move || {
        let live = line.live.lock().unwrap_or_else(PoisonError::into_inner).take();
        drop(live);
    });
}

impl Shelf {
    /// Собирает серверы заново. Те, у кого ничего не изменилось, продолжают работать.
    fn sort(&mut self) {
        let mut old = std::mem::take(&mut self.servers);
        let mut wanted: Vec<(String, Config, Option<Origin>)> =
            self.book.own.iter().map(|(name, config)| (name.clone(), config.clone(), None)).collect();
        for found in &self.found {
            for (name, mut config) in config::parse(&found.text).unwrap_or_default() {
                let origin = Origin {
                    key: format!("{}/{name}", found.plugin),
                    title: found.title.clone(),
                    root: found.root.clone(),
                };
                let grant = self.book.grants.get(&origin.key).filter(|grant| grant.print == config.print());
                let grant = grant.cloned().unwrap_or_default();
                (config.on, config.trusted, config.off) = (grant.on, grant.trusted, grant.off);
                let taken = wanted.iter().any(|(other, ..)| *other == name);
                let name = if taken { format!("{}:{name}", found.plugin) } else { name };
                wanted.push((name, config, Some(origin)));
            }
        }
        for (name, config, origin) in wanted {
            let print = config.print();
            let server = match old.remove(&name) {
                Some(old) if old.print == print && config.on => Server { config, origin, ..old },
                other => {
                    if let Some(old) = other {
                        retire(old.line);
                    }
                    Server { config, origin, print, error: None, busy: false, tried: None, line: Arc::default() }
                }
            };
            self.servers.insert(name, server);
        }
        for server in old.into_values() {
            retire(server.line);
        }
        self.show();
    }

    /// Готовит то, что увидят окно и модель.
    fn show(&mut self) {
        let mut offer = Offer::default();
        let mut views = Vec::new();
        for (name, server) in &self.servers {
            let known = self.known.get(&server.print);
            if let Some(known) = known.filter(|_| server.config.on) {
                offer.add(name, known, &server.config.off);
            }
            let tools = known.map_or(&[][..], |known| known.tools.as_slice()).iter().map(|tool| {
                let own = tool["name"].as_str().unwrap_or_default();
                let about = tool["description"].as_str().unwrap_or_default();
                (own.to_owned(), schema::tidy(about, 160), !server.config.off.contains(own))
            });
            views.push(View {
                name: name.clone(),
                plugin: server.origin.as_ref().map(|origin| origin.title.clone()),
                on: server.config.on,
                trusted: server.config.trusted,
                stage: match &server.error {
                    _ if !server.config.on => Stage::Off,
                    _ if server.busy => Stage::Connecting,
                    Some(error) => Stage::Failed(error.clone()),
                    None if known.is_some() => Stage::Ready,
                    None => Stage::Waiting,
                },
                command: server.config.describe(),
                tools: tools.collect(),
            });
        }
        if *self.views != views {
            self.views = Arc::new(views);
        }
        if *self.offer != offer {
            self.offer = Arc::new(offer);
        }
    }
}
