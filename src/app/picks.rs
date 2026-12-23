//! Окна Windows, в которых выбирают файл или папку. Пока такое окно открыто, чат не замирает.
use super::App;
use crate::hub::Hub;
use anyhow::Result;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pick {
    Model,
    Files,
    Folder,
    Pictures,
    Project,
    Draft,
    Chat,
    Picture,
}

impl App {
    pub(super) fn dialog(
        &mut self,
        pick: Pick,
        work: impl FnOnce() -> Result<Option<PathBuf>> + Send + 'static,
    ) {
        // Второе окно выбора поверх первого только запутает.
        if self.picks.find(|_| true).is_none() {
            self.picks.start(pick, move |_, _| work());
        }
    }

    pub(super) fn pick(&mut self, pick: Pick) {
        self.dialog(pick, move || {
            let dialog = rfd::FileDialog::new();
            Ok(match pick {
                Pick::Model => dialog
                    .set_title("Выберите модель")
                    .add_filter("Модель GGUF", &["gguf"])
                    .pick_file(),
                Pick::Folder => dialog.set_title("Куда сохранять файлы").pick_folder(),
                Pick::Pictures => dialog.set_title("Куда сохранять картинки").pick_folder(),
                Pick::Project | Pick::Draft => {
                    dialog.set_title("Где лежат файлы проекта").pick_folder()
                }
                _ => dialog.set_title("Прикрепить файл").pick_file(),
            })
        });
    }

    pub(super) fn picked(&mut self, hub: &mut Hub) {
        for (pick, result) in self.picks.finished() {
            let path = match result {
                Ok(Some(path)) => path,
                Ok(None) => continue,
                Err(e) => {
                    hub.notice = Some(format!("{e:#}"));
                    continue;
                }
            };
            let text = || path.to_string_lossy().into_owned();
            match pick {
                Pick::Model => self.choose_model(hub, &path),
                Pick::Files => {
                    hub.attach_path(&path);
                    self.focus = true;
                }
                Pick::Folder => hub.desk.settings.workspace = text(),
                Pick::Pictures => hub.desk.settings.keep_pictures_in(text()),
                Pick::Project => hub.place_project(&path),
                Pick::Draft => {
                    if let Some(draft) = &mut self.dialogs.project {
                        draft.workspace = text();
                    }
                }
                Pick::Chat => hub.notice = Some(format!("Чат сохранён: {}", path.display())),
                Pick::Picture => hub.notice = Some(format!("Картинка сохранена: {}", path.display())),
            }
        }
    }

    pub(super) fn export(&mut self, hub: &Hub, id: &str) {
        let Some(chat) = hub.desk.chat(id) else { return };
        let text = chat.markdown();
        let name: String =
            chat.title.chars().map(|c| if "\\/:*?\"<>|".contains(c) { ' ' } else { c }).collect();
        self.dialog(Pick::Chat, move || {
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
}
