//! Куда сохранять файлы и картинки: любой диск и любая папка.
use super::{App, Kind, composer::choice, theme};
use crate::{agent::policy, platform};
use egui_phosphor::regular as icon;
use std::path::{Path, PathBuf};

/// Папка, которую приложение создаёт на выбранном диске.
const FOLDER: &str = "LocalPC Files";

impl App {
    /// Кнопка с нынешней папкой. В меню диски, любая другая папка и «Открыть».
    pub(super) fn place(&mut self, ui: &mut egui::Ui, kind: Kind, short: bool) {
        let files = kind == Kind::PickFolder;
        let (chosen, usual, name) = if files {
            (self.settings.workspace.clone(), policy::desktop(), "Рабочий стол")
        } else {
            let own = crate::paths::data().join("images");
            (self.settings.picture_folder().to_owned(), own, "Папка приложения")
        };
        let now = if chosen.is_empty() { usual.clone() } else { PathBuf::from(&chosen) };
        let shown = if chosen.is_empty() { name.to_owned() } else { brief(&now, short) };
        let button = if short {
            let hint = format!("Сюда помощник сохраняет файлы: {}", now.display());
            theme::quiet(ui, format!("{}  {shown}", icon::FOLDER_SIMPLE), &hint)
        } else {
            theme::second(ui, &format!("{}  {shown}  {}", icon::FOLDER_SIMPLE, icon::CARET_DOWN))
        };
        if button.clicked() {
            self.drives = platform::drives();
        }
        let mut new = None;
        egui::Popup::menu(&button).show(|ui| {
            ui.set_width(330.);
            let path = |p: &Path| p.display().to_string();
            if choice(ui, icon::HOUSE, name, &path(&usual), chosen.is_empty()) {
                new = Some(PathBuf::new());
            }
            let mut listed = chosen.is_empty();
            for drive in &self.drives {
                let folder = drive.root.join(FOLDER);
                let folder = if files { folder } else { folder.join("Картинки") };
                let here = folder == now;
                listed |= here;
                let title = format!("Диск {}", path(&drive.root).trim_end_matches('\\'));
                let about = format!("{} · свободно {}", path(&folder), free(drive.free));
                if choice(ui, icon::HARD_DRIVE, &title, &about, here) {
                    new = Some(folder);
                }
            }
            if !listed {
                choice(ui, icon::FOLDER_SIMPLE, &brief(&now, true), &path(&now), true);
            }
            if choice(ui, icon::FOLDER_PLUS, "Другая папка", "Выбрать или создать самому", false) {
                self.pick(ui.ctx(), kind);
                ui.close();
            }
            if choice(ui, icon::FOLDER_OPEN, "Открыть", "Посмотреть, что уже сохранено", false) {
                self.report(|_| {
                    std::fs::create_dir_all(&now)?;
                    platform::open_path(&now)
                });
                ui.close();
            }
            if new.is_some() {
                ui.close();
            }
        });
        let Some(folder) = new else { return };
        self.report(|app| {
            if !folder.as_os_str().is_empty() {
                std::fs::create_dir_all(&folder)
                    .map_err(|e| anyhow::anyhow!("Не удалось создать {}: {e}", folder.display()))?;
            }
            let folder = folder.to_string_lossy().into_owned();
            if files {
                app.settings.workspace = folder;
            } else {
                app.settings.keep_pictures_in(folder);
            }
            Ok(())
        });
    }
}

/// Под полем ввода места мало: только диск и последняя папка.
fn brief(path: &Path, short: bool) -> String {
    let full = path.display().to_string();
    if !short {
        return full;
    }
    let name = path.file_name().map_or(full.clone(), |n| n.to_string_lossy().into_owned());
    let drive = full.split_once(':').filter(|(d, _)| d.len() == 1).map(|(d, _)| format!("{d}: "));
    format!("{}{}", drive.filter(|_| name != full).unwrap_or_default(), crate::text::clip(&name, 16))
}

fn free(bytes: u64) -> String {
    match bytes / 1_000_000_000 {
        gb @ 1000.. => format!("{:.1} ТБ", gb as f64 / 1000.),
        gb => format!("{gb} ГБ"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_place_has_a_short_name() {
        assert_eq!(brief(Path::new("/home/a/Картинки"), true), "Картинки");
        assert_eq!(brief(Path::new("/home/a"), false), "/home/a");
        #[cfg(windows)]
        {
            assert_eq!(brief(Path::new(r"D:\Работа\Фото"), true), "D: Фото");
            assert_eq!(brief(Path::new(r"D:\"), true), r"D:\");
        }
        assert_eq!((free(412_300_000_000), free(1_870_000_000_000)), ("412 ГБ".into(), "1.9 ТБ".into()));
    }
}
