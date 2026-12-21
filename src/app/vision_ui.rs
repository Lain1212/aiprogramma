use super::*;
use crate::projector::{self, DownloadSpec};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
};

struct Transfer {
    model: PathBuf,
    spec: DownloadSpec,
    received: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<anyhow::Result<PathBuf>>>,
}
impl Drop for Transfer {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[derive(Default)]
pub(super) struct VisionPanel {
    transfer: Option<Transfer>,
    pub(super) message: Option<Result<String, String>>,
    // The active server keeps its original projector until restarted.
    pub active_before_download: Option<String>,
}

impl VisionPanel {
    pub fn busy(&self) -> bool {
        self.transfer.is_some()
    }

    fn start(&mut self, model: PathBuf, spec: DownloadSpec) {
        if self.busy() {
            return;
        }
        let received = Arc::new(AtomicU64::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (source, progress, flag) = (model.clone(), received.clone(), cancel.clone());
        self.message = None;
        match thread::Builder::new()
            .name("vision-download".into())
            .spawn(move || {
                projector::download(&source, &flag, |n| progress.store(n, Ordering::Relaxed))
            }) {
            Ok(worker) => {
                self.transfer = Some(Transfer {
                    model,
                    spec,
                    received,
                    cancel,
                    worker: Some(worker),
                })
            }
            Err(error) => self.message = Some(Err(format!("Не удалось начать загрузку. {error}"))),
        }
    }
}

impl LocalPcAgent {
    pub(super) fn vision_available(&self) -> bool {
        let path = self
            .vision
            .active_before_download
            .as_deref()
            .unwrap_or(&self.settings.mmproj);
        !path.trim().is_empty()
    }

    pub(super) fn poll_vision(&mut self) {
        if !self
            .vision
            .transfer
            .as_ref()
            .and_then(|t| t.worker.as_ref())
            .is_some_and(|w| w.is_finished())
        {
            return;
        }
        let Some(mut t) = self.vision.transfer.take() else {
            return;
        };
        let Some(worker) = t.worker.take() else {
            return;
        };
        let result = worker
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("Поток загрузки Vision прерван")));
        self.vision.message = Some(if t.cancel.load(Ordering::Acquire) {
            Err("Загрузка отменена. Выбор проектора не изменился.".into())
        } else {
            result
                .and_then(|path| self.install_vision(&t.model, &path))
                .map_err(|e| format!("{e:#}"))
        });
    }

    fn install_vision(&mut self, model: &Path, path: &Path) -> anyhow::Result<String> {
        anyhow::ensure!(
            Path::new(self.settings.model_path.trim().trim_matches('"')) == model,
            "Модель изменилась. Файл сохранён в Vision, текущий проектор не изменён."
        );
        let mut next = self.settings.clone();
        next.mmproj = path.to_string_lossy().into_owned();
        next.vision_disabled = false;
        self.store.save_settings(&next)?;
        if self.session.is_some() && self.settings.mmproj != next.mmproj {
            self.vision
                .active_before_download
                .get_or_insert_with(|| self.settings.mmproj.clone());
        }
        self.settings = next;
        Ok(format!(
            "SHA-256 совпала. Выбран {}",
            path.file_name().unwrap_or_default().to_string_lossy()
        ))
    }

    pub(super) fn vision_settings(&mut self, ui: &mut egui::Ui) {
        let dir = match projector::vision_dir() {
            Ok(dir) => dir,
            Err(e) => {
                ui.colored_label(
                    Color32::LIGHT_RED,
                    format!("Нет доступа к папке Vision. {e}"),
                );
                return;
            }
        };
        let model = Path::new(self.settings.model_path.trim().trim_matches('"')).to_owned();
        let spec = projector::download_spec(&model);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Vision · проектор для снимков").strong());
            if ui
                .add_enabled(dir.is_dir(), egui::Button::new("Открыть папку"))
                .on_hover_text(dir.display().to_string())
                .clicked()
            {
                if let Err(e) = open_vision(&dir) {
                    self.vision.message = Some(Err(e.to_string()))
                }
            }
        });
        if let Some(t) = &self.vision.transfer {
            let done = t.received.load(Ordering::Relaxed);
            let total = t.spec.bytes;
            ui.label(t.spec.name);
            ui.horizontal(|ui| {
                ui.add(
                    egui::ProgressBar::new((done as f32 / total as f32).min(1.0))
                        .desired_width((ui.available_width() - 140.).max(130.))
                        .text(format!(
                            "{:.1} из {:.1} МБ · {:.0}%",
                            done as f64 / 1e6,
                            total as f64 / 1e6,
                            100. * done as f64 / total as f64
                        )),
                );
                if t.cancel.load(Ordering::Acquire) {
                    ui.small("Отменяю…");
                } else if ui.button("Отменить").clicked() {
                    t.cancel.store(true, Ordering::Release);
                }
            });
        } else if let Some(spec) = spec {
            let existing = dir.join(spec.name).is_file();
            ui.horizontal_wrapped(|ui| {
                let label = if existing {
                    "Проверить и выбрать Vision"
                } else {
                    "Скачать Vision"
                };
                if ui
                    .add_enabled(
                        !self.runtime_starting && !self.installing,
                        egui::Button::new(RichText::new(label).strong().color(Color32::WHITE))
                            .fill(ACCENT),
                    )
                    .on_hover_text(if existing {
                        "Сверить файл с SHA-256 и выбрать без повторной загрузки"
                    } else {
                        "Загрузить с Hugging Face и выбрать после проверки SHA-256"
                    })
                    .clicked()
                {
                    self.vision.start(model.clone(), spec);
                }
                ui.label(format!("{} · {:.0} МБ", spec.name, spec.bytes as f64 / 1e6));
            });
        } else {
            ui.add_enabled(false, egui::Button::new("Скачать Vision"));
            ui.small(if model.as_os_str().is_empty() {
                "Сначала выберите основную модель GGUF."
            } else {
                "Для этой модели нет проверенной загрузки. Укажите совместимый mmproj вручную."
            });
        }
        ui.small(format!("Папка рядом с программой · {}", dir.display()));
        if let Some(message) = &self.vision.message {
            match message {
                Ok(s) => {
                    ui.colored_label(GREEN, s);
                }
                Err(e) => {
                    ui.colored_label(Color32::LIGHT_RED, e);
                }
            }
        }
        if self.vision.active_before_download.is_some() {
            ui.colored_label(
                Color32::LIGHT_YELLOW,
                "Новый проектор сохранён. Чтобы применить его, выключите и снова включите модель.",
            );
        }
    }
}

fn open_vision(dir: &Path) -> anyhow::Result<()> {
    let root = std::env::var_os("SystemRoot").context("Не найдена папка Windows")?;
    std::process::Command::new(Path::new(&root).join("explorer.exe"))
        .arg(dir)
        .spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn app() -> anyhow::Result<LocalPcAgent> {
        let dir = std::env::temp_dir().join(format!("vision-ui-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir)?;
        LocalPcAgent::from_store(AppStore {
            chats_dir: dir.clone(),
            memory_path: dir.join("memory.md"),
            settings_path: dir.join("settings.json"),
        })
    }
    #[test]
    fn completion_persists_but_does_not_change_live_session() -> anyhow::Result<()> {
        let mut a = app()?;
        a.settings.model_path = "model.gguf".into();
        a.settings.mmproj.clear();
        a.settings.vision_disabled = true;
        a.session = Some(Session::test_channel().0);
        let path = Path::new("Vision/mmproj.gguf");
        assert!(a.install_vision(Path::new("previous.gguf"), path).is_err());
        assert!(a.settings.mmproj.is_empty());
        a.install_vision(Path::new("model.gguf"), path)?;
        assert!(!a.vision_available());
        assert_eq!(a.store.load_settings().mmproj, "Vision/mmproj.gguf");
        assert!(!a.store.load_settings().vision_disabled);
        a.stop_model("test");
        assert!(a.vision_available());
        Ok(())
    }
}
