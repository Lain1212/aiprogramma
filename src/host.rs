use crate::{
    chat::{Delta, Failure, Reply},
    runtime::{Config, Event, Outbox, Ready, Session},
};
use anyhow::Result;
use serde_json::Value;
use std::{
    sync::{Arc, mpsc::Receiver},
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Off,
    Loading(String, Option<f32>),
    Ready(Ready),
    Failed(String),
}

pub enum Signal {
    Ready,
    Delta(Delta),
    Done(Result<Reply, Failure>),
    Parked,
    Fell,
    Down(String),
}

#[cfg(test)]
#[derive(Default)]
pub struct Probe {
    pub seed: Option<u64>,
    pub replies: Vec<Reply>,
    pub next: Option<(Session, Receiver<Event>)>,
}

#[cfg(test)]
impl Probe {
    fn season(&self, mut body: Value) -> Value {
        if let Some(seed) = self.seed {
            body["seed"] = seed.into();
        }
        body
    }
}

struct Away {
    config: Config,
    status: Status,
}

pub struct Host {
    #[cfg(test)]
    pub probe: Probe,
    session: Option<Session>,
    rx: Option<Receiver<Event>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    pub status: Status,
    used: Instant,
    stale: usize,
    busy: bool,
    config: Config,
    away: Option<Away>,
    whole: bool,
}

impl Host {
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self {
            #[cfg(test)]
            probe: Probe::default(),
            session: None,
            rx: None,
            wake,
            status: Status::Off,
            used: Instant::now(),
            stale: 0,
            busy: false,
            config: Config::default(),
            away: None,
            whole: false,
        }
    }

    fn open(&mut self) -> Result<(Session, Receiver<Event>)> {
        #[cfg(test)]
        if let Some(next) = self.probe.next.take() {
            return Ok(next);
        }
        let wake = self.wake.clone();
        let (out, rx) = Outbox::new(move || wake());
        Ok((Session::start(self.config.clone(), out)?, rx))
    }

    pub fn start(&mut self, config: Config) {
        self.stop();
        self.config = config;
        match self.open() {
            Ok((session, rx)) => {
                self.session = Some(session);
                self.rx = Some(rx);
                self.status = Status::Loading("Запускаю модель".into(), None);
            }
            Err(e) => self.status = Status::Failed(format!("{e:#}")),
        }
        self.used = Instant::now();
    }

    pub fn stop(&mut self) {
        self.session = None;
        self.rx = None;
        self.stale = 0;
        self.busy = false;
        self.away = None;
        self.whole = false;
        self.status = Status::Off;
    }

    pub fn park(&mut self) -> bool {
        let (Status::Ready(ready), Some(session)) = (&self.status, &mut self.session) else {
            return false;
        };
        session.cancel();
        if session.park().is_err() {
            return false;
        }
        let config = Config { context: ready.ctx, resume: true, ..self.config.clone() };
        let status = Status::Loading("Освобождаю место быстрой модели".into(), None);
        self.away = Some(Away { config, status: std::mem::replace(&mut self.status, status) });
        true
    }

    pub fn parked(&self) -> bool {
        self.session.is_none() && self.away.is_some()
    }

    pub fn unpark(&mut self) {
        if self.session.is_none()
            && let Some(away) = self.away.take()
        {
            self.start(away.config);
        }
    }

    pub fn whole(&mut self) -> bool {
        std::mem::take(&mut self.whole)
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn ready(&self) -> Option<&Ready> {
        match &self.status {
            Status::Ready(r) => Some(r),
            _ => None,
        }
    }

    pub fn running(&self) -> bool {
        self.session.is_some() || self.away.is_some()
    }

    pub fn ask(&mut self, body: Value) -> Result<()> {
        self.used = Instant::now();
        #[cfg(test)]
        let body = self.probe.season(body);
        let Some(session) = &mut self.session else { anyhow::bail!("Модель выключена") };
        session.ask(body)?;
        self.busy = true;
        Ok(())
    }

    pub fn warm(&mut self, body: Value) {
        let Some(session) = &mut self.session else { return };
        session.cancel();
        if session.warm(body).is_ok() {
            self.used = Instant::now();
            self.stale += 1;
        }
    }

    pub fn cancel(&mut self) {
        if self.busy
            && let Some(session) = &self.session
        {
            session.cancel();
            self.stale += 1;
            self.busy = false;
        }
    }

    pub fn poll(&mut self) -> Option<Signal> {
        loop {
            match self.rx.as_ref()?.try_recv().ok()? {
                Event::Progress(label, part) => self.status = Status::Loading(label, part),
                Event::Ready(ready) => {
                    self.status = Status::Ready(ready);
                    self.used = Instant::now();
                    return Some(Signal::Ready);
                }
                Event::Delta(delta @ Delta::Reading(_)) => return Some(Signal::Delta(delta)),
                Event::Delta(_) if self.stale > 0 => (),
                Event::Done(_) if self.stale > 0 => self.stale -= 1,
                Event::Delta(delta) => return Some(Signal::Delta(delta)),
                Event::Done(result) => {
                    self.busy = false;
                    self.used = Instant::now();
                    #[cfg(test)]
                    self.probe.replies.extend(result.as_ref().ok().cloned());
                    return Some(Signal::Done(result));
                }
                Event::Restored => self.whole = true,
                Event::Parked(true) => {
                    let away = self.away.take();
                    self.stop();
                    self.away = away;
                    self.status = Status::Loading("Ждёт, пока ищет быстрая модель".into(), None);
                    return Some(Signal::Parked);
                }
                Event::Parked(false) => {
                    self.whole = true;
                    if let Some(away) = self.away.take() {
                        self.status = away.status;
                    }
                    return Some(Signal::Ready);
                }
                Event::Fell => {
                    self.away = None;
                    self.stale = 0;
                    self.busy = false;
                    self.status = Status::Loading("Модель упала, перезапускаю".into(), None);
                    if let Some(session) = &mut self.session {
                        session.fell();
                    }
                    return Some(Signal::Fell);
                }
                Event::Exited(error) => {
                    self.stop();
                    self.status = Status::Failed(error.clone());
                    return Some(Signal::Down(error));
                }
            }
        }
    }

    pub fn rest(&mut self, minutes: u32) {
        let limit = Duration::from_secs(u64::from(minutes) * 60);
        if minutes > 0 && !self.busy && self.ready().is_some() && self.used.elapsed() > limit {
            self.stop();
        }
    }

    #[cfg(test)]
    pub fn settled(&self) -> bool {
        self.stale == 0 && !self.busy
    }

    #[cfg(test)]
    pub fn rehearse(&mut self) -> (Outbox, impl Fn() -> Option<Value> + use<>) {
        let (session, asked) = Session::fake();
        let (out, rx) = Outbox::new(|| ());
        self.probe.next = Some((session, rx));
        (out, asked)
    }

    #[cfg(test)]
    pub fn fake(ready: Ready) -> (Self, Outbox, impl Fn() -> Option<Value>) {
        let mut host = Self::new(Arc::new(|| ()));
        let (session, asked) = Session::fake();
        let (out, rx) = Outbox::new(|| ());
        host.session = Some(session);
        host.rx = Some(rx);
        host.status = Status::Ready(ready);
        (host, out, asked)
    }
}
