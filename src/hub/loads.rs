//! Загрузки: модели, зрение, голос, плагины, новая версия. Могут идти сразу несколько.
use super::{Hub, Place};
use crate::{
    catalog,
    front::Wish,
    jobs::Done,
    paths, platform,
    plugins::Order,
    progress::Progress,
    projector, update, voice,
};
use std::{path::PathBuf, sync::atomic::AtomicBool};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Какая модель и какой вариант: обычный или без цензуры.
    Model(usize, usize),
    Vision,
    Voice,
    Update,
    Plugin(Option<usize>),
    /// Разрешение в брандмауэре.
    Door,
    /// Выключение или сон компьютера.
    Power,
    /// Ответ вставляется в чужую программу.
    Paste,
}

impl Hub {
    fn load(
        &mut self,
        kind: Kind,
        work: impl FnOnce(&Progress, &AtomicBool) -> Done + Send + 'static,
    ) {
        self.notice = None;
        if !self.jobs.start(kind, work) {
            self.notice = Some("Это уже скачивается".into());
        }
    }

    pub fn install_model(&mut self, index: usize, which: usize) {
        let kind = Kind::Model(index, which);
        self.wanted = Some(kind);
        self.load(kind, move |out, stop| {
            catalog::ITEMS[index].builds[which].install(out, stop).map(Some)
        });
    }

    pub fn install_plugin(&mut self, order: Order, offer: Option<usize>) {
        self.load(Kind::Plugin(offer), move |out, stop| {
            order.install(&paths::plugins(), out, stop).map(Some)
        });
    }

    pub fn install_vision(&mut self) {
        if let Some(asset) = self.desk.missing_vision {
            self.load(Kind::Vision, move |out, stop| {
                projector::install(asset, out, stop).map(Some)
            });
        }
    }

    pub fn install_voice(&mut self) {
        self.load(Kind::Voice, |out, stop| voice::install(&voice::folder(), out, stop).map(Some));
    }

    pub fn open_door(&mut self) {
        self.load(Kind::Door, |_, _| platform::open_door().map(|()| None));
    }

    pub fn look_for_update(&mut self) {
        let bell = self.bell.clone();
        self.update.run(move || bell.ring());
    }

    pub fn renew(&mut self) {
        if self.fresh.is_some() {
            return self.relaunch();
        }
        if let update::State::Found(release) = self.update.state() {
            self.load(Kind::Update, move |out, stop| {
                update::download(&release, out, stop).map(Some)
            });
        }
    }

    pub fn relaunch(&mut self) {
        let Some(new) = self.fresh.take() else { return };
        self.halt("Приложение обновилось");
        self.report(|hub| hub.desk.save());
        self.report(|hub| hub.desk.store.save_settings(&hub.desk.settings));
        self.desk.agent.host.stop();
        match update::apply(&new, !self.front.opened()) {
            Ok(()) => self.front.ask(Wish::Exit),
            Err(e) => self.notice = Some(format!("{e:#}")),
        }
    }

    pub(super) fn collect(&mut self) {
        for (kind, result) in self.jobs.finished() {
            match result {
                Ok(path) => self.arrived(kind, path),
                Err(e) => self.notice = Some(format!("{e:#}")),
            }
        }
    }

    fn arrived(&mut self, kind: Kind, path: Option<PathBuf>) {
        match (kind, path) {
            (Kind::Model(..), Some(path)) => {
                if self.wanted == Some(kind) && self.desk.agent.idle() {
                    self.choose_model(&path);
                    self.place = Some(Place::Chat);
                } else {
                    self.desk.refresh_models();
                    self.notice = Some("Модель скачалась. Выбрать её можно под полем ввода".into());
                }
            }
            (Kind::Vision, _) => {
                self.desk.look_for_vision();
                if self.desk.agent.idle() && self.desk.agent.host.running() {
                    self.desk.agent.host.stop();
                    self.desk.start_model();
                }
            }
            (Kind::Update, Some(path)) => {
                self.fresh = Some(path);
                let free = self.draft.text.trim().is_empty() && self.draft.images.is_empty();
                if self.desk.agent.idle() && free {
                    self.relaunch();
                }
            }
            (Kind::Plugin(_), Some(_)) => self.refresh_plugins(),
            (Kind::Voice, Some(_)) => {
                self.talk.installed = true;
                self.tune_voice();
            }
            (_, None) | (Kind::Door | Kind::Power | Kind::Paste, _) => (),
        }
    }
}
