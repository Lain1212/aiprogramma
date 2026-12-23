//! Дорога к компьютеру не из дома. Телефон и компьютер находят друг друга через ретранслятор iroh, а потом
//! по возможности соединяются напрямую. По этому проводу идёт тот же разговор, что и дома: сертификат
//! и ключ телефона проверяет обычный сервер.
use super::{Shared, lock, wire::Door};
use crate::platform::write_atomic;
use anyhow::{Context, Result, anyhow};
use iroh::{
    Endpoint, RelayMode, RelayUrl, SecretKey, Watcher,
    endpoint::{Incoming, RecvStream, RelayStatus, SendStream, presets},
};
use std::{
    fs,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::Duration,
};
use tokio::{
    io,
    net::TcpStream,
    sync::watch,
    task::JoinSet,
    time::{self, Instant},
};

pub const ALPN: &[u8] = b"localpc/1";
/// По этому слову телефон понимает, что его больше не знают.
pub const STRANGER: &str = "stranger";
const GUESTS: usize = 16;
/// Больше соединений сразу один телефон не открывает, а домашним тоже нужно место.
const TALKS: u32 = 16;
/// Сколько ждать ретранслятор, прежде чем сказать, что с ним не ладится.
const PATIENCE: Duration = Duration::from_secs(20);
const FAREWELL: Duration = Duration::from_secs(3);
const PAUSES: (Duration, Duration) = (Duration::from_secs(5), Duration::from_secs(120));

/// Можно ли сейчас дойти до компьютера не из дома.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Reach {
    #[default]
    Closed,
    Opening,
    Open(Door),
    Stuck(String),
}

impl Reach {
    pub fn door(&self) -> Option<Door> {
        match self {
            Self::Open(door) => Some(door.clone()),
            _ => None,
        }
    }

    /// Для окна. Пусто, если доступ выключен.
    #[cfg_attr(not(test), expect(dead_code, reason = "Окно покажет это, когда появится переключатель"))]
    pub fn words(&self) -> &str {
        match self {
            Self::Closed => "",
            Self::Opening => "Ищу, через кого телефон найдёт компьютер",
            Self::Open(_) => "Готово. Телефон, которому это разрешено, найдёт компьютер не из дома",
            Self::Stuck(why) => why,
        }
    }
}

/// К какому серверу вести телефоны и через чей ретранслятор. Пустой адрес — общие.
#[derive(Clone, PartialEq)]
pub struct Wish {
    pub port: u16,
    pub relay: String,
}

pub struct Away {
    file: PathBuf,
    wish: Option<watch::Sender<Option<Wish>>>,
}

impl Away {
    pub fn new(dir: &Path) -> Self {
        Self { file: dir.join("away.key"), wish: None }
    }

    /// Открывает дорогу, а `None` закрывает. Поток появляется, когда дорога понадобилась впервые.
    pub fn wish(&mut self, shared: &Arc<Shared>, wish: Option<Wish>) {
        if self.wish.is_none() && wish.is_none() {
            return;
        }
        let sender = self.wish.get_or_insert_with(|| {
            let (sender, wishes) = watch::channel(None);
            let (file, shared) = (self.file.clone(), shared.clone());
            thread::spawn(move || run(&file, &shared, wishes));
            sender
        });
        sender.send_if_modified(|known| {
            let news = *known != wish;
            if news {
                *known = wish;
            }
            news
        });
    }
}

fn tell(shared: &Shared, reach: Reach) {
    let news = {
        let mut known = lock(&shared.reach);
        let news = *known != reach;
        *known = reach;
        news
    };
    if news {
        (shared.wake)();
    }
}

fn run(file: &Path, shared: &Arc<Shared>, wishes: watch::Receiver<Option<Wish>>) {
    match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime.block_on(keep(file, shared, wishes)),
        Err(e) => tell(shared, Reach::Stuck(e.to_string())),
    }
}

/// Держит дорогу открытой, пока её просят. Отправитель пропадает вместе с приложением.
async fn keep(file: &Path, shared: &Arc<Shared>, mut wishes: watch::Receiver<Option<Wish>>) {
    let mut pause = PAUSES.0;
    while wishes.has_changed().is_ok() {
        let Some(wish) = wishes.borrow_and_update().clone() else {
            tell(shared, Reach::Closed);
            let _ = wishes.changed().await;
            continue;
        };
        tell(shared, Reach::Opening);
        let trouble = match open(file, &wish.relay).await {
            Ok(endpoint) => {
                pause = PAUSES.0;
                let trouble = tokio::select! {
                    trouble = host(shared, &endpoint, wish.port) => Some(trouble),
                    _ = wishes.changed() => None,
                };
                tell(shared, Reach::Closed);
                let _ = time::timeout(FAREWELL, endpoint.close()).await;
                trouble
            }
            Err(e) => Some(e),
        };
        if let Some(e) = trouble {
            tell(shared, Reach::Stuck(format!("{e:#}")));
            tokio::select! {
                () = time::sleep(pause) => pause = (pause * 2).min(PAUSES.1),
                _ = wishes.changed() => {}
            }
        }
    }
}

/// По этому ключу телефон узнаёт компьютер, где бы тот ни был.
fn secret(file: &Path) -> Result<SecretKey> {
    if let Ok(bytes) = fs::read(file)
        && let Ok(bytes) = <[u8; 32]>::try_from(bytes)
    {
        return Ok(SecretKey::from_bytes(&bytes));
    }
    let secret = SecretKey::generate();
    write_atomic(file, &secret.to_bytes())?;
    Ok(secret)
}

async fn open(file: &Path, relay: &str) -> Result<Endpoint> {
    let mut builder =
        Endpoint::builder(presets::N0).secret_key(secret(file)?).alpns(vec![ALPN.to_vec()]);
    if !relay.is_empty() {
        let own = relay.parse::<RelayUrl>().ok().filter(|url| url.has_host());
        let own = own.context("Адрес ретранслятора должен выглядеть так: https://relay.example.com")?;
        builder = builder.relay_mode(RelayMode::custom([own]));
    }
    builder.bind().await.map_err(|e| anyhow!("Не удалось открыть доступ не из дома: {e}"))
}

/// Принимает телефоны и следит, есть ли через кого им прийти. Возвращается, только если связь пропала совсем.
pub async fn host(shared: &Arc<Shared>, endpoint: &Endpoint, port: u16) -> anyhow::Error {
    let mut relays = endpoint.home_relay_status();
    let mut guests = JoinSet::new();
    let mut late = Instant::now() + PATIENCE;
    loop {
        let relay = relays.get().iter().find(|relay| relay.is_connected()).map(RelayStatus::url).cloned();
        let (open, waiting) = (relay.is_some(), Instant::now() < late);
        tell(
            shared,
            match relay {
                Some(relay) => {
                    Reach::Open(Door { id: endpoint.id().to_string(), relay: relay.to_string() })
                }
                None if waiting => Reach::Opening,
                None => Reach::Stuck(
                    "Нет связи с ретранслятором, поэтому не из дома компьютер пока не найти. Проверьте интернет, VPN и брандмауэр".into(),
                ),
            },
        );
        tokio::select! {
            news = relays.updated() => {
                if news.is_err() {
                    return anyhow!("Связь закрылась");
                }
                if open {
                    late = Instant::now() + PATIENCE;
                }
            }
            () = time::sleep_until(late), if !open && waiting => {}
            Some(_) = guests.join_next() => {}
            guest = endpoint.accept() => match guest {
                Some(guest) if guests.len() < GUESTS => {
                    guests.spawn(welcome(shared.clone(), guest, port));
                }
                Some(guest) => guest.refuse(),
                None => return anyhow!("Связь закрылась"),
            },
        }
    }
}

/// Пускает только телефон, который назвал свой ключ дома. Отвязанный теряет и уже открытую связь.
async fn welcome(shared: Arc<Shared>, guest: Incoming, port: u16) {
    let Ok(phone) = guest.await else { return };
    let id = phone.remote_id().to_string();
    phone.set_max_concurrent_bi_streams(TALKS.into());
    let mut gate = shared.gate.subscribe();
    let mut talks = JoinSet::new();
    while shared.keys().welcome_from_away(&id) {
        tokio::select! {
            _ = gate.changed() => {}
            Some(_) = talks.join_next() => {}
            talk = phone.accept_bi() => match talk {
                Ok((answer, ask)) => _ = talks.spawn(carry(answer, ask, port)),
                Err(_) => return,
            },
        }
    }
    phone.close(1u32.into(), STRANGER.as_bytes());
}

/// Соединяет телефон с обычным сервером, как будто он пришёл из домашней сети.
async fn carry(answer: SendStream, ask: RecvStream, port: u16) -> io::Result<()> {
    let mut server = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await?;
    server.set_nodelay(true)?;
    io::copy_bidirectional(&mut io::join(ask, answer), &mut server).await?;
    Ok(())
}
