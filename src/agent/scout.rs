use super::{Agent, Env, State, gauge::Gauge};
use crate::{
    catalog,
    host::{Host, Signal},
    runtime::{self, Config, Seat, Verdict},
    storage::{AppSettings, ChatThread},
};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
};

pub struct Scout {
    pub(super) host: Host,
    pub(super) gauge: Gauge,
    pub(super) name: String,
    pub(super) model: Option<PathBuf>,
    weighing: Option<Receiver<Verdict>>,
    seat: Option<Seat>,
    tired: bool,
    wake: Arc<dyn Fn() + Send + Sync>,
    #[cfg(test)]
    pub(super) verdict: Option<Verdict>,
}

impl Scout {
    pub(super) fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self {
            host: Host::new(wake.clone()),
            gauge: Gauge::default(),
            name: String::new(),
            model: None,
            weighing: None,
            seat: None,
            tired: false,
            wake,
            #[cfg(test)]
            verdict: None,
        }
    }

    pub fn choose(&mut self, main: &str, models: &[PathBuf]) {
        self.model = catalog::lighter(Path::new(main), models);
        self.name = self.model.as_deref().and_then(catalog::title).unwrap_or_else(|| "Быстрая".into());
    }

    pub(super) fn known(&self) -> bool {
        self.model.is_some()
    }

    pub(super) fn busy(&self) -> bool {
        self.weighing.is_some() || self.host.running()
    }

    pub(super) fn dismiss(&mut self) {
        self.weighing = None;
        self.seat = None;
        self.tired = false;
        self.host.stop();
    }

    fn config(&self, settings: &AppSettings) -> Option<Config> {
        let model = self.model.as_ref().filter(|_| !self.tired)?;
        Some(Config {
            model: model.to_string_lossy().into_owned(),
            server: settings.llama_server_path.clone(),
            gentle: settings.gentle,
            ..Config::default()
        })
    }

    fn weigh(&mut self, main: Config, on_card: bool, light: Config, tasks: usize) {
        let (tx, rx) = mpsc::channel();
        self.weighing = Some(rx);
        #[cfg(test)]
        if let Some(verdict) = self.verdict {
            let _ = tx.send(verdict);
            return;
        }
        let wake = self.wake.clone();
        thread::spawn(move || {
            let verdict = runtime::weigh(&main, on_card, &light, tasks);
            let _ = tx.send(verdict.unwrap_or(Verdict::Own));
            wake();
        });
    }

    fn weighed(&mut self) -> Option<Verdict> {
        let verdict = match self.weighing.as_ref()?.try_recv() {
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Verdict::Own,
            Ok(verdict) => verdict,
        };
        self.weighing = None;
        Some(verdict)
    }
}

impl Agent {
    pub(super) fn call_scout(&mut self, env: &Env, tasks: usize) -> bool {
        if self.scout.host.ready().is_some() {
            return false;
        }
        let (Some(light), Some(ready)) = (self.scout.config(env.settings), self.host.ready()) else {
            return false;
        };
        let on_card = ready.gpu;
        self.scout.weigh(self.host.config().clone(), on_card, light, tasks);
        self.state = State::Working("Выбираю, кто быстрее прочитает".into());
        true
    }

    pub(super) fn tend_scout(&mut self, chat: &mut ChatThread, env: &Env) -> bool {
        let mut changed = false;
        if let Some(verdict) = self.scout.weighed() {
            changed = true;
            match verdict {
                Verdict::Beside(seat) => self.raise(chat, env, seat),
                Verdict::Instead(seat) if self.host.park() => {
                    self.scout.seat = Some(seat);
                    self.state = State::Waiting;
                }
                Verdict::Instead(_) | Verdict::Own => self.help(chat, env),
            }
        }
        while let Some(signal) = self.scout.host.poll() {
            changed = true;
            match signal {
                Signal::Ready => self.help(chat, env),
                Signal::Delta(delta) => self.overhear(delta),
                Signal::Done(result) => self.helper_answered(chat, env, result),
                Signal::Fell | Signal::Down(_) => self.lose_scout(chat, env),
                Signal::Parked => (),
            }
        }
        changed
    }

    pub(super) fn stepped_aside(&mut self, chat: &mut ChatThread, env: &Env) {
        match self.scout.seat.take() {
            Some(seat) => self.raise(chat, env, seat),
            None => self.host.unpark(),
        }
    }

    fn raise(&mut self, chat: &mut ChatThread, env: &Env, seat: Seat) {
        let Some(config) = self.scout.config(env.settings) else { return self.help(chat, env) };
        self.scout.host.start(Config { seat: Some(seat), ..config });
        self.state = State::Working(format!("Загружаю модель «{}»", self.scout.name));
    }

    fn lose_scout(&mut self, chat: &mut ChatThread, env: &Env) {
        self.scout.host.stop();
        self.scout.tired = true;
        let Some(crew) = self.crew.as_mut().filter(|crew| crew.listens()) else { return };
        crew.rewind();
        self.help(chat, env);
    }
}
