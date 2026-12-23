//! Принимает телефоны и отвечает им. Чаты он не трогает: просит об этом окно.
use super::{
    Call, Shared,
    http::{self, Request, Stream},
    lock,
    view::Thread,
    wire::{Away, Heard, Kept, Knock, Trouble, Welcome},
};
use anyhow::{Context, Result, bail, ensure};
use rustls::{ServerConnection, StreamOwned};
use serde::Serialize;
use serde_json::Value;
use std::{
    fs::File,
    io::{Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

pub const OLD: &str = "Этого компьютер пока не умеет. Обновите приложение на компьютере";
const PATIENCE: Duration = Duration::from_secs(20);
const PULSE: Duration = Duration::from_secs(4);
const GUESTS: usize = 32;
const SMALL: u64 = 512 * 1024;
const LARGE: u64 = 32 * 1024 * 1024;

pub struct Server {
    pub port: u16,
    pub stop: Arc<AtomicBool>,
}

impl Server {
    pub fn start(port: u16, shared: Arc<Shared>) -> Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))
            .or_else(|_| TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)))
            .context("Не удалось открыть доступ для телефона")?;
        let port = listener.local_addr()?.port();
        let stop = Arc::<AtomicBool>::default();
        let (flag, guests) = (stop.clone(), Arc::<AtomicUsize>::default());
        thread::spawn(move || {
            for stream in listener.incoming() {
                if flag.load(Ordering::Acquire) {
                    return;
                }
                let Ok(stream) = stream else {
                    thread::sleep(Duration::from_millis(100));
                    continue;
                };
                if guests.load(Ordering::Acquire) >= GUESTS {
                    continue;
                }
                guests.fetch_add(1, Ordering::AcqRel);
                let (shared, flag, guests) = (shared.clone(), flag.clone(), guests.clone());
                thread::spawn(move || {
                    let visit = std::panic::AssertUnwindSafe(|| welcome(stream, &shared, &flag));
                    let _ = std::panic::catch_unwind(visit);
                    guests.fetch_sub(1, Ordering::AcqRel);
                });
            }
        });
        Ok(Self { port, stop })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Поток ждёт следующего гостя: пусть дождётся и увидит, что пора закрываться.
        let _ = TcpStream::connect_timeout(
            &(Ipv4Addr::LOCALHOST, self.port).into(),
            Duration::from_millis(300),
        );
    }
}

fn welcome(stream: TcpStream, shared: &Shared, stop: &AtomicBool) -> Result<()> {
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    stream.set_nodelay(true)?;
    let session = ServerConnection::new(shared.identity.config.clone())?;
    let mut stream = StreamOwned::new(session, stream);
    let mut rest = Vec::new();
    loop {
        let Some(request) = http::read(&mut stream, &mut rest)? else { return Ok(()) };
        // Пока ждали просьбу, доступ могли выключить.
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        let known = shared.keys().known(&request.key).is_some();
        let (method, path) = (request.method.as_str(), request.path.as_str());
        if known && (method, path) == ("POST", "/file") {
            let kept = take(&mut stream, &mut rest, shared, &request);
            let whole = kept.is_ok();
            reply(&mut stream, kept)?;
            if !whole {
                // Остаток файла мог застрять в соединении.
                return Ok(());
            }
            continue;
        }
        let limit = if known && ["/image", "/hear"].contains(&path) { LARGE } else { SMALL };
        let body = http::body(&mut stream, &mut rest, request.size, limit)?;
        if (method, path) == ("POST", "/pair") {
            reply(&mut stream, pair(shared, &body))?;
            continue;
        }
        if !known {
            let why = Trouble { error: "Телефон не привязан к этому компьютеру".into() };
            http::write(&mut stream, 401, "application/json", &serde_json::to_vec(&why)?)?;
            continue;
        }
        if method == "GET" {
            if path == "/live" {
                live(&mut stream, shared, stop, &request)?;
            } else {
                match thing(shared, path) {
                    Ok((kind, size, mut body)) => http::send(&mut stream, 200, kind, size, &mut body)?,
                    Err(e) => reply::<()>(&mut stream, Err(e))?,
                }
            }
            continue;
        }
        reply(&mut stream, answer(shared, &request, &body))?;
    }
}

fn kind(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG") { "image/png" } else { "image/jpeg" }
}

fn reply<T: Serialize>(stream: &mut impl Write, answer: Result<T>) -> Result<()> {
    let (status, body) = match answer {
        Ok(body) => (200, serde_json::to_vec(&body)?),
        Err(e) => (400, serde_json::to_vec(&Trouble { error: format!("{e:#}") })?),
    };
    http::write(stream, status, "application/json", &body)
}

fn pair(shared: &Shared, body: &[u8]) -> Result<Welcome> {
    let knock: Knock = serde_json::from_slice(body)?;
    let key = shared.keys().pair(&knock.code, &knock.name)?;
    shared.hurry();
    (shared.wake)();
    Ok(Welcome { key, pc: shared.name.clone() })
}

/// Принимает файл сразу на диск: в памяти ему не место.
fn take<S: Read + Write>(
    stream: &mut S,
    rest: &mut Vec<u8>,
    shared: &Shared,
    request: &Request,
) -> Result<Kept> {
    let name = request.query.get("name").map_or("", String::as_str);
    let mut coming = lock(&shared.inbox).expect(name, request.size)?;
    if request.polite {
        http::go_on(stream)?;
    }
    http::pour(stream, rest, request.size, &mut coming.file)?;
    coming.file.sync_all().context("Не удалось записать файл")?;
    Ok(Kept { name: lock(&shared.inbox).keep(coming) })
}

type Body = Box<dyn Read>;

/// То, что телефон забирает целиком: картинка, снимок экрана или предложенный файл.
fn thing(shared: &Shared, path: &str) -> Result<(&'static str, u64, Body)> {
    if let Some(id) = path.strip_prefix("/parcel/") {
        let path = shared.ask(|back| Call::Parcel(id.to_owned(), back))?;
        let file = File::open(path).context("Этого файла на компьютере больше нет")?;
        return Ok(("application/octet-stream", file.metadata()?.len(), Box::new(file)));
    }
    let bytes = if let Some(name) = path.strip_prefix("/image/") {
        let path = shared.ask(|back| Call::Picture(name.to_owned(), back))?;
        std::fs::read(path).context("Картинка не найдена")?
    } else if path == "/screen" {
        (shared.screen)()?
    } else {
        bail!(OLD)
    };
    Ok((kind(&bytes), bytes.len() as u64, Box::new(std::io::Cursor::new(bytes))))
}

fn answer(shared: &Shared, request: &Request, body: &[u8]) -> Result<Value> {
    let done = match (request.method.as_str(), request.path.as_str()) {
        ("POST", "/order") => {
            let order = serde_json::from_slice(body).context("Непонятная просьба")?;
            serde_json::to_value(shared.ask(|back| Call::Order(order, back))?)
        }
        ("POST", "/image") => {
            let bytes = crate::images::shrink(body)?;
            serde_json::to_value(Kept { name: shared.ask(|back| Call::Keep(bytes, back))? })
        }
        ("POST", "/hear") => {
            ensure!(body.len() >= 2, "Ничего не слышно");
            let (pairs, _) = body.as_chunks::<2>();
            let samples: Vec<_> = pairs.iter().map(|pair| i16::from_le_bytes(*pair)).collect();
            serde_json::to_value(Heard { text: (shared.ears)(&samples)? })
        }
        ("POST", "/away") => {
            let away: Away = serde_json::from_slice(body)?;
            let real = away.id.is_empty() || away.id.parse::<iroh::EndpointId>().is_ok();
            ensure!(real, "Непонятное имя телефона");
            shared.keys().introduce(&request.key, &away.id)?;
            shared.hurry();
            serde_json::to_value(away)
        }
        _ => bail!(OLD),
    };
    Ok(done?)
}

/// Пока жив, окно готовит для телефона этот чат.
struct Watch<'a> {
    shared: &'a Shared,
    chat: String,
    /// Приложение на экране, а не слушает из кармана.
    open: bool,
}

impl<'a> Watch<'a> {
    fn new(shared: &'a Shared, chat: String, open: bool) -> Self {
        shared.board().watch(&chat, open);
        (shared.wake)();
        Self { shared, chat, open }
    }
}

impl Drop for Watch<'_> {
    fn drop(&mut self) {
        self.shared.board().leave(&self.chat, self.open);
        (self.shared.wake)();
    }
}

fn live<S: Read + Write>(
    stream: &mut S,
    shared: &Shared,
    stop: &AtomicBool,
    request: &Request,
) -> Result<()> {
    let chat = request.query.get("chat").cloned().unwrap_or_default();
    let open = request.query.get("open").is_some_and(|open| open == "1");
    let watch = Watch::new(shared, chat.clone(), open);
    let mut out = Stream::open(stream)?;
    let (mut seen, mut home, mut thread) = (0, "".into(), Thread::default());
    let mut told = false;
    while !stop.load(Ordering::Acquire) && shared.keys().known(&request.key).is_some() {
        let news = shared.news(seen, PULSE, &chat);
        seen = news.version;
        let mut quiet = true;
        if news.home != home && !news.home.is_empty() {
            home = news.home;
            out.line(&format!("{{\"home\":{home}}}"))?;
            quiet = false;
        }
        if let Some(next) = news.thread {
            if let Some(from) = next.changed_since(&thread) {
                let items = next.items[from..].join(",");
                let head = &next.head;
                out.line(&format!("{{\"chat\":{head},\"from\":{from},\"items\":[{items}]}}"))?;
                quiet = false;
            }
            thread = next;
            told = false;
        } else if news.gone && !std::mem::replace(&mut told, true) {
            out.line(r#"{"gone":true}"#)?;
            quiet = false;
        }
        if quiet {
            out.line("{}")?;
        }
    }
    drop(watch);
    out.close()
}

pub type Back<T> = mpsc::Sender<Result<T>>;
