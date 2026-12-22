//! Телефон в домашней сети управляет тем же столом, что и окно на компьютере.
mod beacon;
mod http;
mod keys;
mod orders;
mod server;
#[cfg(test)]
mod tests;
mod view;

pub use keys::Device;
pub use view::Hearing;

use crate::desk::Desk;
use anyhow::{Context, Result};
use keys::{Identity, Keys};
use orders::{Done, Order};
use server::{Back, Server};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant},
};
use view::{Home, Thread};

const PORT: u16 = 47821;
const OFTEN: Duration = Duration::from_millis(90);
const ANSWERS: Duration = Duration::from_secs(20);

type Ears = Box<dyn Fn(&[i16]) -> Result<String> + Send + Sync>;
type Screen = fn() -> Result<Vec<u8>>;

enum Call {
    Order(Order, Back<Done>),
    Keep(Vec<u8>, Back<String>),
    Picture(String, Back<PathBuf>),
}

#[derive(Default)]
struct Board {
    version: u64,
    home: Arc<str>,
    /// `None` — такого чата нет.
    threads: HashMap<String, Option<Thread>>,
    watched: HashMap<String, usize>,
}

struct News {
    version: u64,
    home: Arc<str>,
    thread: Option<Thread>,
    gone: bool,
}

impl Board {
    fn watch(&mut self, chat: &str) {
        *self.watched.entry(chat.to_owned()).or_default() += 1;
    }

    fn leave(&mut self, chat: &str) {
        if let Some(count) = self.watched.get_mut(chat) {
            *count -= 1;
            if *count == 0 {
                self.watched.remove(chat);
                self.threads.remove(chat);
            }
        }
    }
}

struct Shared {
    identity: Identity,
    name: String,
    keys: Mutex<Keys>,
    board: Mutex<Board>,
    changed: Condvar,
    calls: Sender<Call>,
    ears: Ears,
    screen: Screen,
    wake: Arc<dyn Fn() + Send + Sync>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn keys(&self) -> MutexGuard<'_, Keys> {
        lock(&self.keys)
    }

    fn board(&self) -> MutexGuard<'_, Board> {
        lock(&self.board)
    }

    /// Будит всех, кто слушает: пусть заметят, что доступа больше нет.
    fn hurry(&self) {
        self.board().version += 1;
        self.changed.notify_all();
    }

    /// Просит окно и ждёт ответа.
    fn ask<T>(&self, call: impl FnOnce(Back<T>) -> Call) -> Result<T> {
        let (back, answer) = mpsc::channel();
        self.calls.send(call(back)).ok().context("Приложение закрывается")?;
        (self.wake)();
        answer.recv_timeout(ANSWERS).context("Компьютер не ответил")?
    }

    /// Ждёт, пока на доске что-нибудь изменится, но не дольше `wait`.
    fn news(&self, seen: u64, wait: Duration, chat: &str) -> News {
        let same = |board: &mut Board| board.version == seen;
        let (board, _) = self
            .changed
            .wait_timeout_while(self.board(), wait, same)
            .unwrap_or_else(PoisonError::into_inner);
        let thread = board.threads.get(chat);
        News {
            version: board.version,
            home: board.home.clone(),
            gone: matches!(thread, Some(None)),
            thread: thread.cloned().flatten(),
        }
    }
}

pub struct Phone {
    shared: Arc<Shared>,
    calls: Receiver<Call>,
    server: Option<Server>,
    told: Option<Instant>,
    /// Адреса компьютера и когда их смотрели: окну нельзя спрашивать о них на каждый кадр.
    hosts: Option<(Instant, String)>,
}

impl Phone {
    pub fn new(
        dir: &Path,
        name: String,
        ears: impl Fn(&[i16]) -> Result<String> + Send + Sync + 'static,
        screen: Screen,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Self> {
        let (tx, calls) = mpsc::channel();
        let shared = Arc::new(Shared {
            identity: Identity::open(dir)?,
            name,
            keys: Mutex::new(Keys::open(dir)),
            board: Mutex::default(),
            changed: Condvar::new(),
            calls: tx,
            ears: Box::new(ears),
            screen,
            wake,
        });
        Ok(Self { shared, calls, server: None, told: None, hosts: None })
    }

    pub fn turn(&mut self, on: bool) -> Result<()> {
        if !on {
            self.server = None;
            self.shared.keys().revoke_invite();
            self.shared.hurry();
        } else if self.server.is_none() {
            let server = Server::start(PORT, self.shared.clone())?;
            let print = self.shared.identity.print.clone();
            // Без маяка телефон не найдёт компьютер только после смены адреса.
            let _ = beacon::listen(PORT, server.port, print, server.stop.clone());
            self.server = Some(server);
        }
        Ok(())
    }

    /// Ссылка для QR-кода: где искать компьютер, как его узнать и одноразовый код.
    pub fn invite(&mut self) -> Option<String> {
        let server = self.server.as_ref()?;
        let fresh = |(seen, _): &(Instant, String)| seen.elapsed() < Duration::from_secs(5);
        let (_, hosts) = match self.hosts.take().filter(fresh) {
            Some(known) => self.hosts.insert(known),
            None => {
                let hosts: Vec<_> = beacon::addresses().iter().map(ToString::to_string).collect();
                self.hosts.insert((Instant::now(), hosts.join(",")))
            }
        };
        let mut url = reqwest::Url::parse("localpc://pair").ok()?;
        url.query_pairs_mut()
            .append_pair("h", hosts)
            .append_pair("p", &server.port.to_string())
            .append_pair("f", &self.shared.identity.print)
            .append_pair("c", &self.shared.keys().invite());
        Some(url.into())
    }

    pub fn devices(&self) -> Vec<Device> {
        self.shared.keys().devices.clone()
    }

    pub fn forget(&self, id: &str) -> Result<()> {
        self.shared.keys().forget(id)?;
        self.shared.hurry();
        Ok(())
    }

    /// Выполняет просьбы телефона. `true` — он просит скачать голос.
    pub fn serve(&mut self, desk: &mut Desk) -> bool {
        let mut voice = false;
        while let Ok(call) = self.calls.try_recv() {
            match call {
                Call::Order(Order::Voice, back) => {
                    voice = true;
                    let _ = back.send(Ok(Done::default()));
                }
                Call::Order(order, back) => _ = back.send(orders::carry_out(desk, order)),
                Call::Keep(bytes, back) => _ = back.send(desk.store.save_image(&bytes)),
                Call::Picture(name, back) => {
                    let path = desk.store.image_path(&name).context("Картинка не найдена");
                    _ = back.send(path)
                }
            }
            self.told = None;
        }
        voice
    }

    /// Показывает телефонам, что изменилось. Возвращает, когда заглянуть ещё раз.
    pub fn show(&mut self, desk: &Desk, voice: &Hearing) -> Option<Duration> {
        self.server.as_ref()?;
        let mut board = self.shared.board();
        if board.watched.is_empty() {
            return None;
        }
        let fresh = board.watched.keys().any(|id| !id.is_empty() && !board.threads.contains_key(id));
        let since = self.told.map_or(OFTEN, |told| told.elapsed());
        if since < OFTEN && !fresh && board.version > 0 {
            return Some(OFTEN - since);
        }
        self.told = Some(Instant::now());
        let mut changed = false;
        let home = serde_json::to_string(&Home::of(desk, &self.shared.name, voice));
        if let Ok(home) = home
            && *home != *board.home
        {
            board.home = home.into();
            changed = true;
        }
        for id in board.watched.keys().filter(|id| !id.is_empty()).cloned().collect::<Vec<_>>() {
            let before = board.threads.get(&id).cloned().flatten().unwrap_or_default();
            let next = Thread::of(desk, &id, &before);
            changed |= next.as_ref().is_none_or(|next| next.changed_since(&before).is_some());
            board.threads.insert(id, next);
        }
        if changed || board.version == 0 || fresh {
            board.version += 1;
            self.shared.changed.notify_all();
        }
        None
    }
}
