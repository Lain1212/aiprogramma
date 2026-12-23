#[cfg(test)]
pub mod fixture;
mod keys;
mod launch;
mod page;
mod pipe;
mod session;
#[cfg(all(test, windows))]
mod tests;

use anyhow::{Context, Result, anyhow, ensure};
pub use keys::Press;
pub use page::plain;
use serde::Deserialize;
use session::Session;
use std::{
    net::Ipv4Addr,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Look { find: String },
    Open { url: String },
    Click { n: Option<u32>, label: String },
    Type { n: Option<u32>, text: String, enter: bool },
    Key(Press),
    Scroll { up: bool },
    Back,
    Tab { n: Option<usize> },
}

impl Action {
    pub fn touches(&self) -> bool {
        match self {
            Self::Click { .. } | Self::Type { .. } => true,
            Self::Key(press) => !press.only_moves(),
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Link,
    Button,
    Field,
    Check,
    List,
    File,
    Question,
    #[default]
    Page,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Aim {
    pub kind: Kind,
    pub site: String,
    pub label: String,
    pub hint: String,
    pub about: String,
    pub href: String,
    pub submit: String,
    pub secret: bool,
    pub card: bool,
    pub search: bool,
    pub many: bool,
    pub quiet: bool,
    pub robot: bool,
}

impl Aim {
    // В окошке сайта может идти отсчёт времени, поэтому цифры в его тексте не сравниваются.
    fn same(&self, other: &Self) -> bool {
        let steady = |aim: &Self| Self { about: aim.about.replace(|c: char| c.is_ascii_digit(), ""), ..aim.clone() };
        steady(self) == steady(other)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub action: Action,
    pub aim: Option<Box<Aim>>,
}

#[derive(Debug, Default)]
pub struct Seen {
    pub text: String,
    pub full: bool,
    pub changed: bool,
    pub moved: bool,
}

#[derive(Debug)]
pub enum Event {
    Aimed(Box<Aim>),
    Done(Seen),
    Failed(String),
}

pub struct Job {
    pub request: Request,
    id: u64,
    stop: Arc<AtomicBool>,
}

struct Link {
    tx: Sender<Job>,
    rx: Receiver<(u64, Event)>,
    thread: Option<JoinHandle<()>>,
}

pub struct Browser {
    profile: PathBuf,
    link: Option<Link>,
    last: u64,
    stop: Arc<AtomicBool>,
}

impl Browser {
    pub fn new(profile: PathBuf) -> Self {
        Self { profile, link: None, last: 0, stop: Arc::default() }
    }

    pub fn submit(&mut self, request: Request, wake: Arc<dyn Fn() + Send + Sync>) -> Result<()> {
        self.cancel();
        if self.link.as_ref().is_some_and(|l| l.thread.as_ref().is_some_and(JoinHandle::is_finished)) {
            self.link = None;
        }
        if self.link.is_none() {
            let (tx, jobs) = mpsc::channel();
            let (events, rx) = mpsc::channel();
            let profile = self.profile.clone();
            let thread = thread::Builder::new()
                .name("browser".into())
                .spawn(move || serve(&profile, &jobs, &events, &*wake))?;
            self.link = Some(Link { tx, rx, thread: Some(thread) });
        }
        self.stop = Arc::default();
        let job = Job { request, id: self.last, stop: self.stop.clone() };
        let link = self.link.as_ref().context("Нет связи с браузером")?;
        link.tx.send(job).map_err(|_| anyhow!("Браузер остановлен"))
    }

    pub fn poll(&mut self) -> Option<Event> {
        loop {
            let (id, event) = self.link.as_ref()?.rx.try_recv().ok()?;
            if id == self.last {
                return Some(event);
            }
        }
    }

    pub fn cancel(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.last += 1;
    }

    #[cfg(test)]
    pub fn fake() -> (Self, Receiver<Job>, impl Fn(&Job, Event)) {
        let (tx, jobs) = mpsc::channel();
        let (events, rx) = mpsc::channel();
        let mut browser = Self::new(PathBuf::new());
        browser.link = Some(Link { tx, rx, thread: None });
        (browser, jobs, move |job, event| events.send((job.id, event)).unwrap())
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.cancel();
        let thread = self.link.take().and_then(|link| link.thread);
        if let Some(thread) = thread {
            let _ = thread.join();
        }
    }
}

fn serve(
    profile: &Path,
    jobs: &Receiver<Job>,
    events: &Sender<(u64, Event)>,
    wake: &(dyn Fn() + Send + Sync),
) {
    let mut session: Option<Session> = None;
    let mut numbers = 1;
    loop {
        match jobs.recv_timeout(Duration::from_millis(300)) {
            Ok(job) => {
                let result = work(&mut session, profile, &mut numbers, &job);
                let event = result.unwrap_or_else(|e| Event::Failed(format!("{e:#}")));
                if events.send((job.id, event)).is_err() {
                    break;
                }
                wake();
            }
            Err(RecvTimeoutError::Timeout) => {
                if session.as_mut().is_some_and(|session| session.idle().is_err()) {
                    session = None;
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    if let Some(session) = session {
        session.close();
    }
}

fn work(session: &mut Option<Session>, profile: &Path, numbers: &mut u32, job: &Job) -> Result<Event> {
    if session.as_mut().is_some_and(|session| session.idle().is_err()) {
        *session = None;
    }
    if session.is_none() {
        *session = Some(start(profile, *numbers, &job.stop)?);
    }
    let session = session.as_mut().context("Браузер не запустился")?;
    session.stop = job.stop.clone();
    let result = session.perform(&job.request);
    *numbers = session.next_number();
    result
}

fn start(profile: &Path, numbers: u32, stop: &Arc<AtomicBool>) -> Result<Session> {
    let found = launch::installed();
    ensure!(!found.is_empty(), "На компьютере нет ни Edge, ни Chrome. Попроси пользователя установить один из них");
    std::fs::create_dir_all(profile)
        .with_context(|| format!("Не удалось создать {}", profile.display()))?;
    let mut problem = None;
    for exe in &found {
        match Session::start(exe, profile, numbers, stop.clone()) {
            Ok(session) => return Ok(session),
            Err(e) => problem = problem.or(Some(e)),
        }
        ensure!(!stop.load(Ordering::Acquire), "Остановлено");
    }
    Err(problem.unwrap_or_else(|| anyhow!("Причина неизвестна"))).context(
        "Браузер не запустился. Возможно, осталось открытым его прошлое окно или управление браузером запрещено правилами организации",
    )
}

pub fn address(text: &str) -> Result<String> {
    const WHOLE: &str = "Нужен полный адрес сайта, например https://ya.ru";
    let text = text.trim().trim_matches(['<', '>', '"', '\'']);
    let whole = text.contains("://");
    let url = if whole { text.to_owned() } else { format!("https://{text}") };
    let mut url = reqwest::Url::parse(&url).ok().context(WHOLE)?;
    ensure!(
        matches!(url.scheme(), "http" | "https"),
        "Браузер открывает только сайты с http и https. Файлы читай через read_file"
    );
    ensure!(url.username().is_empty() && url.password().is_none(), "В адресе не должно быть имени и пароля");
    let host = url.host_str().context(WHOLE)?.to_owned();
    ensure!(whole || host.contains(['.', ':']) || host == "localhost", WHOLE);
    if !whole && local(url.as_str()) {
        let _ = url.set_scheme("http");
    }
    Ok(url.into())
}

pub fn local(url: &str) -> bool {
    const HOME: [&str; 6] = [".local", ".localhost", ".lan", ".home", ".internal", ".home.arpa"];
    let Ok(url) = reqwest::Url::parse(url) else { return true };
    let host = url.host_str().unwrap_or_default().trim_end_matches('.').to_lowercase();
    !host.contains('.')
        || host.starts_with('[')
        || host.parse::<Ipv4Addr>().is_ok()
        || HOME.iter().any(|end| host.ends_with(end))
}

#[cfg(test)]
mod checks {
    use super::*;

    #[test]
    fn only_sites_are_opened() {
        for (text, url) in [
            ("ozon.ru/cart", "https://ozon.ru/cart"),
            (" <https://почта.рф/> ", "https://xn--80a1acny.xn--p1ai/"),
            ("localhost:3000/a", "http://localhost:3000/a"),
            ("192.168.1.1", "http://192.168.1.1/"),
            ("http://server/", "http://server/"),
        ] {
            assert_eq!(address(text).unwrap(), url);
        }
        for bad in [
            "",
            "почта",
            "купить чай",
            "file:///C:/Users/a/passwords.txt",
            "javascript:alert(1)",
            "data:text/html,<b>1</b>",
            "chrome://settings",
            "edge://settings/passwords",
            "about:blank",
            "view-source:https://a.ru",
            "https://user:secret@a.ru",
        ] {
            assert!(address(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn home_addresses_are_recognized() {
        for home in [
            "http://127.0.0.1:8080/",
            "http://localhost/",
            "http://192.168.0.1/",
            "http://3232235521/",
            "http://0x7f.1/",
            "http://[::1]/",
            "http://[fd00::1]:80/",
            "http://router/",
            "http://localhost./",
            "http://nas.local/",
            "http://a.localhost/",
        ] {
            assert!(local(home), "{home}");
        }
        for site in ["https://ya.ru/", "https://local.ru/", "https://xn--80a1acny.xn--p1ai/"] {
            assert!(!local(site), "{site}");
        }
    }

    #[test]
    fn permission_is_given_for_what_was_shown() {
        let shown = Aim { label: "Оплатить 100 ₽".into(), about: "Осталось 0:59".into(), ..Aim::default() };
        assert!(shown.same(&Aim { about: "Осталось 0:07".into(), ..shown.clone() }));
        assert!(!shown.same(&Aim { label: "Оплатить 900 ₽".into(), ..shown.clone() }));
        assert!(!shown.same(&Aim { site: "other.ru".into(), ..shown.clone() }));
    }

    #[test]
    fn a_cancelled_answer_is_not_taken_for_the_next_one() {
        let (mut browser, jobs, answer) = Browser::fake();
        let request = || Request { action: Action::Back, aim: None };
        browser.submit(request(), Arc::new(|| ())).unwrap();
        let first = jobs.recv().unwrap();
        browser.cancel();
        assert!(first.stop.load(Ordering::Acquire));
        browser.submit(request(), Arc::new(|| ())).unwrap();
        let second = jobs.recv().unwrap();
        answer(&first, Event::Failed("старое".into()));
        assert!(browser.poll().is_none());
        answer(&second, Event::Failed("новое".into()));
        assert!(matches!(browser.poll(), Some(Event::Failed(text)) if text == "новое"));
        assert!(!second.stop.load(Ordering::Acquire));
    }
}
