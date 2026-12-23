//! Телефон управляет тем же столом, что и окно на компьютере: дома по Wi-Fi, а если разрешено, то и снаружи.
mod away;
mod beacon;
mod http;
mod inbox;
mod keys;
#[cfg(test)]
mod kotlin;
mod orders;
mod server;
#[cfg(test)]
mod tests;
mod view;
mod wire;

pub use away::Reach;
pub use keys::Device;
pub use wire::{Ears, Hearing};

use crate::desk::Desk;
use anyhow::{Context, Result};
use away::{Away, Wish};
use inbox::Inbox;
use keys::{Identity, Keys};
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
use tokio::sync::watch;
use view::Thread;
use wire::{Done, Home, Order};

const PORT: u16 = 47821;
const OFTEN: Duration = Duration::from_millis(90);
const ANSWERS: Duration = Duration::from_secs(20);

type Hear = Box<dyn Fn(&[i16]) -> Result<String> + Send + Sync>;
type Screen = fn() -> Result<Vec<u8>>;

enum Call {
    Order(Order, Back<Done>),
    Keep(Vec<u8>, Back<String>),
    Picture(String, Back<PathBuf>),
    Parcel(String, Back<PathBuf>),
}

#[derive(Default)]
struct Board {
    version: u64,
    home: Arc<str>,
    /// `None` — такого чата нет.
    threads: HashMap<String, Option<Thread>>,
    watched: HashMap<String, usize>,
    /// На скольких телефонах приложение сейчас на экране.
    open: usize,
}

struct News {
    version: u64,
    home: Arc<str>,
    thread: Option<Thread>,
    gone: bool,
}

impl Board {
    fn watch(&mut self, chat: &str, open: bool) {
        *self.watched.entry(chat.to_owned()).or_default() += 1;
        self.open += usize::from(open);
    }

    fn leave(&mut self, chat: &str, open: bool) {
        self.open -= usize::from(open);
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
    inbox: Mutex<Inbox>,
    reach: Mutex<Reach>,
    /// Звонит, когда кто-то из телефонов мог потерять доступ: снаружи соединения висят отдельно.
    gate: watch::Sender<()>,
    changed: Condvar,
    calls: Sender<Call>,
    ears: Hear,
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
        self.gate.send_replace(());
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

/// Что телефон показывает, кроме чатов.
#[derive(Clone, Default)]
pub struct Around {
    pub voice: Hearing,
    /// Компьютер вот-вот выключится или уснёт.
    pub leaving: Option<String>,
}

/// О чём телефон просит само приложение, а не помощника.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wishes {
    /// Скачать голос.
    pub voice: bool,
    /// Не выключать компьютер.
    pub stay: bool,
}

pub struct Phone {
    shared: Arc<Shared>,
    calls: Receiver<Call>,
    server: Option<Server>,
    away: Away,
    told: Option<Instant>,
    /// Адреса компьютера и когда их смотрели: окну нельзя спрашивать о них на каждый кадр.
    hosts: Option<(Instant, String)>,
}

impl Phone {
    pub fn new(
        dir: &Path,
        downloads: PathBuf,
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
            inbox: Mutex::new(Inbox::new(downloads)),
            reach: Mutex::default(),
            gate: watch::Sender::new(()),
            changed: Condvar::new(),
            calls: tx,
            ears: Box::new(ears),
            screen,
            wake,
        });
        Ok(Self { shared, calls, server: None, away: Away::new(dir), told: None, hosts: None })
    }

    pub fn turn(&mut self, on: bool) -> Result<()> {
        if !on {
            self.server = None;
            self.away.wish(&self.shared, None);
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

    /// Пускать ли телефон не из дома. Без домашнего входа вести его некуда. Пустой `relay` — общие серверы.
    pub fn away(&mut self, on: bool, relay: &str) {
        let server = self.server.as_ref().filter(|_| on);
        let wish = server.map(|server| Wish { port: server.port, relay: relay.trim().into() });
        self.away.wish(&self.shared, wish);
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

    /// Можно ли сейчас дойти до компьютера не из дома.
    pub fn reach(&self) -> Reach {
        lock(&self.shared.reach).clone()
    }

    /// Выполняет просьбы телефона. Возвращает те, что не к помощнику.
    pub fn serve(&mut self, desk: &mut Desk) -> Wishes {
        let mut wishes = Wishes::default();
        desk.agent.parcels.open = self.shared.board().open > 0;
        while let Ok(call) = self.calls.try_recv() {
            match call {
                Call::Order(Order::Voice, back) => {
                    wishes.voice = true;
                    let _ = back.send(Ok(Done::default()));
                }
                Call::Order(Order::Stay, back) => {
                    wishes.stay = true;
                    let _ = back.send(Ok(Done::default()));
                }
                Call::Order(order, back) => {
                    let done = orders::carry_out(desk, &mut lock(&self.shared.inbox), order);
                    let _ = back.send(done);
                }
                Call::Keep(bytes, back) => _ = back.send(desk.store.save_image(&bytes)),
                Call::Picture(name, back) => {
                    let path = desk.store.image_path(&name).context("Картинка не найдена");
                    _ = back.send(path)
                }
                Call::Parcel(id, back) => {
                    let parcel = desk.agent.parcels.waiting().find(|parcel| parcel.id == id);
                    let path = parcel.map(|parcel| parcel.path.clone());
                    _ = back.send(path.context("Этот файл больше не предлагают"))
                }
            }
            self.told = None;
        }
        wishes
    }

    /// Показывает телефонам, что изменилось. Возвращает, когда заглянуть ещё раз.
    pub fn show(&mut self, desk: &Desk, around: &Around) -> Option<Duration> {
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
        let door = lock(&self.shared.reach).door();
        let home = serde_json::to_string(&Home::of(desk, &self.shared.name, around, door));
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
