//! Принимает телефоны и отвечает им. Чаты он не трогает: просит об этом окно.
use super::{
    Call, Shared,
    http::{self, Request, Stream},
    orders::{Done, Order},
    view::Thread,
};
use anyhow::{Context, Result, bail, ensure};
use rustls::{ServerConnection, StreamOwned};
use serde_json::{Value, json};
use std::{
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

const PATIENCE: Duration = Duration::from_secs(20);
const PULSE: Duration = Duration::from_secs(4);
const GUESTS: usize = 32;
const SMALL: usize = 512 * 1024;
const LARGE: usize = 32 * 1024 * 1024;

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
    let limit = |path: &str| if ["/image", "/hear"].contains(&path) { LARGE } else { SMALL };
    loop {
        let Some(request) = http::read(&mut stream, &mut rest, limit)? else { return Ok(()) };
        // Пока ждали просьбу, доступ могли выключить.
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        if request.method == "POST" && request.path == "/pair" {
            let answer = pair(shared, &request);
            reply(&mut stream, answer)?;
            continue;
        }
        if shared.keys().known(&request.key).is_none() {
            let why = json!({"error":"Телефон не привязан к этому компьютеру"}).to_string();
            http::write(&mut stream, 401, "application/json", why.as_bytes())?;
            continue;
        }
        match (request.method.as_str(), request.path.as_str()) {
            ("GET", "/live") => live(&mut stream, shared, stop, &request)?,
            ("GET", "/screen") => match (shared.screen)() {
                Ok(bytes) => http::write(&mut stream, 200, "image/jpeg", &bytes)?,
                Err(e) => reply(&mut stream, Err(e))?,
            },
            ("GET", path) if path.starts_with("/image/") => {
                match picture(shared, &path["/image/".len()..]) {
                    Ok(bytes) => http::write(&mut stream, 200, kind(&bytes), &bytes)?,
                    Err(e) => reply(&mut stream, Err(e))?,
                }
            }
            _ => reply(&mut stream, answer(shared, request))?,
        }
    }
}

fn kind(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG") { "image/png" } else { "image/jpeg" }
}

fn reply(stream: &mut impl Write, answer: Result<Value>) -> Result<()> {
    let (status, body) = match answer {
        Ok(body) => (200, body),
        Err(e) => (400, json!({"error":format!("{e:#}")})),
    };
    http::write(stream, status, "application/json", body.to_string().as_bytes())
}

fn pair(shared: &Shared, request: &Request) -> Result<Value> {
    let asked: Value = serde_json::from_slice(&request.body)?;
    let text = |key: &str| asked[key].as_str().unwrap_or_default();
    let key = shared.keys().pair(text("code"), text("name"))?;
    (shared.wake)();
    Ok(json!({"key":key,"pc":shared.name}))
}

fn answer(shared: &Shared, request: Request) -> Result<Value> {
    match (request.method.as_str(), request.path.as_str()) {
        ("POST", "/order") => {
            let order: Order = serde_json::from_slice(&request.body).context("Непонятная просьба")?;
            let done = shared.ask(|back| Call::Order(order, back))?;
            Ok(serde_json::to_value::<Done>(done)?)
        }
        ("POST", "/image") => {
            let bytes = crate::images::shrink(&request.body)?;
            Ok(json!({"name":shared.ask(|back| Call::Keep(bytes, back))?}))
        }
        ("POST", "/hear") => {
            ensure!(request.body.len() >= 2, "Ничего не слышно");
            let (pairs, _) = request.body.as_chunks::<2>();
            let samples: Vec<_> = pairs.iter().map(|pair| i16::from_le_bytes(*pair)).collect();
            Ok(json!({"text":(shared.ears)(&samples)?}))
        }
        _ => bail!("Этого компьютер пока не умеет. Обновите приложение на компьютере"),
    }
}

fn picture(shared: &Shared, name: &str) -> Result<Vec<u8>> {
    let path = shared.ask(|back| Call::Picture(name.to_owned(), back))?;
    std::fs::read(path).context("Картинка не найдена")
}

/// Пока жив, окно готовит для телефона этот чат.
struct Watch<'a>(&'a Shared, String);

impl<'a> Watch<'a> {
    fn new(shared: &'a Shared, chat: &str) -> Self {
        shared.board().watch(chat);
        (shared.wake)();
        Self(shared, chat.to_owned())
    }
}

impl Drop for Watch<'_> {
    fn drop(&mut self) {
        self.0.board().leave(&self.1);
    }
}

fn live<S: Read + Write>(
    stream: &mut S,
    shared: &Shared,
    stop: &AtomicBool,
    request: &Request,
) -> Result<()> {
    let chat = request.query.get("chat").cloned().unwrap_or_default();
    let watch = Watch::new(shared, &chat);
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
