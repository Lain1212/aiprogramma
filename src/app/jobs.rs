use super::App;
use crate::{
    paths,
    plugins::Order,
    progress::{Part, Progress},
    update,
};
use anyhow::Result;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
};

pub(super) struct Job {
    pub kind: Kind,
    pub label: String,
    pub part: Option<f32>,
    pub stop: Arc<AtomicBool>,
    pub progress: Receiver<Part>,
    pub result: Receiver<Result<Option<PathBuf>>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// Какая модель и какой вариант: обычный или без цензуры.
    Model(usize, usize),
    Vision,
    PickModel,
    PickFiles,
    PickFolder,
    PickPictures,
    PickProject,
    PickDraft,
    Export,
    SavePicture,
    Update,
    Plugin(Option<usize>),
    Voice,
    Door,
}

impl App {
    pub(super) fn spawn(
        &mut self,
        ctx: &egui::Context,
        kind: Kind,
        work: impl FnOnce(&Progress, &AtomicBool) -> Result<Option<PathBuf>> + Send + 'static,
    ) {
        if self.job.is_some() {
            self.notice = Some("Сначала закончится то, что уже скачивается или открыто".into());
            return;
        }
        let stop = Arc::<AtomicBool>::default();
        let (flag, wake) = (stop.clone(), ctx.clone());
        let (out, progress) = Progress::channel({
            let ctx = ctx.clone();
            move || ctx.request_repaint()
        });
        let (tx, result) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(work(&out, &flag));
            wake.request_repaint();
        });
        self.job = Some(Job { kind, label: String::new(), part: None, stop, progress, result });
    }

    pub(super) fn poll_job(&mut self, ctx: &egui::Context) {
        let Some(job) = &mut self.job else { return };
        while let Ok(part) = job.progress.try_recv() {
            (job.label, job.part) = part;
        }
        let result = match job.result.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err(anyhow::anyhow!("Внутренняя ошибка фоновой задачи")),
        };
        let (kind, stopped) = (job.kind, job.stop.load(Ordering::Acquire));
        self.job = None;
        match (kind, result) {
            (_, Err(_)) if stopped => (),
            (_, Err(e)) => self.notice = Some(format!("{e:#}")),
            (Kind::Model(..) | Kind::PickModel, Ok(Some(path))) => {
                self.choose_model(&path);
            }
            (Kind::PickFiles, Ok(Some(path))) => self.attach_path(&path),
            (Kind::PickFolder, Ok(Some(path))) => {
                self.desk.settings.workspace = path.to_string_lossy().into_owned()
            }
            (Kind::PickPictures, Ok(Some(path))) => {
                self.desk.settings.keep_pictures_in(path.to_string_lossy().into_owned())
            }
            (Kind::PickProject, Ok(Some(path))) => self.place_project(&path),
            (Kind::PickDraft, Ok(Some(path))) => {
                if let Some(draft) = &mut self.dialogs.project {
                    draft.workspace = path.to_string_lossy().into_owned();
                }
            }
            (Kind::Vision, Ok(_)) => {
                self.desk.look_for_vision();
                if self.desk.agent.idle() && self.desk.agent.host.running() {
                    self.desk.agent.host.stop();
                    self.desk.start_model();
                }
            }
            (Kind::Export, Ok(Some(path))) => {
                self.notice = Some(format!("Чат сохранён: {}", path.display()))
            }
            (Kind::SavePicture, Ok(Some(path))) => {
                self.notice = Some(format!("Картинка сохранена: {}", path.display()))
            }
            (Kind::Update, Ok(Some(path))) => {
                self.fresh = Some(path);
                let free = self.input.trim().is_empty() && self.attached.is_empty();
                if self.desk.agent.idle() && free {
                    self.relaunch(ctx);
                }
            }
            (Kind::Plugin(_), Ok(Some(_))) => {
                self.link.clear();
                self.refresh_plugins();
            }
            (Kind::Voice, Ok(Some(_))) => {
                self.talk.installed = true;
                self.tune_voice(ctx);
            }
            (Kind::Door, Ok(Some(_))) | (_, Ok(None)) => (),
        }
    }

    pub(super) fn install_plugin(
        &mut self,
        ctx: &egui::Context,
        order: Order,
        offer: Option<usize>,
    ) {
        self.spawn(ctx, Kind::Plugin(offer), move |out, stop| {
            order.install(&paths::plugins(), out, stop).map(Some)
        });
    }

    pub(super) fn renew(&mut self, ctx: &egui::Context) {
        if self.fresh.is_some() {
            return self.relaunch(ctx);
        }
        if let update::State::Found(release) = self.update.state() {
            self.notice = None;
            self.spawn(ctx, Kind::Update, move |out, stop| {
                update::download(&release, out, stop).map(Some)
            });
        }
    }

    pub(super) fn relaunch(&mut self, ctx: &egui::Context) {
        let Some(new) = self.fresh.take() else { return };
        self.halt("Приложение обновилось");
        let saved = self.desk.save();
        self.report(|_| saved);
        self.report(|app| app.desk.store.save_settings(&app.desk.settings));
        self.desk.agent.host.stop();
        match update::apply(&new) {
            Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Err(e) => self.notice = Some(format!("{e:#}")),
        }
    }

    pub(super) fn export(&mut self, ctx: &egui::Context, id: &str) {
        let Some(chat) = self.desk.chat(id) else { return };
        let text = chat.markdown();
        let name: String =
            chat.title.chars().map(|c| if "\\/:*?\"<>|".contains(c) { ' ' } else { c }).collect();
        self.spawn(ctx, Kind::Export, move |_, _| {
            let file = rfd::FileDialog::new()
                .set_title("Сохранить чат")
                .set_file_name(format!("{}.md", name.trim()))
                .save_file();
            if let Some(path) = &file {
                std::fs::write(path, text)?;
            }
            Ok(file)
        });
    }

    pub(super) fn pick(&mut self, ctx: &egui::Context, kind: Kind) {
        self.spawn(ctx, kind, move |_, _| {
            let dialog = rfd::FileDialog::new();
            Ok(match kind {
                Kind::PickModel => dialog
                    .set_title("Выберите модель")
                    .add_filter("Модель GGUF", &["gguf"])
                    .pick_file(),
                Kind::PickFolder => dialog.set_title("Куда сохранять файлы").pick_folder(),
                Kind::PickPictures => dialog.set_title("Куда сохранять картинки").pick_folder(),
                Kind::PickProject | Kind::PickDraft => {
                    dialog.set_title("Где лежат файлы проекта").pick_folder()
                }
                _ => dialog.set_title("Прикрепить файл").pick_file(),
            })
        });
    }

    pub(super) fn install_vision(&mut self, ctx: &egui::Context) {
        if let Some(asset) = self.desk.missing_vision {
            self.spawn(ctx, Kind::Vision, move |out, stop| {
                crate::projector::install(asset, out, stop).map(Some)
            });
        }
    }
}
