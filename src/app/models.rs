//! Выбор и загрузка модели, её состояние в шапке.
use super::{App, Kind, Page, theme};
use crate::{catalog, host::Status, model};
use egui::{Align, Frame, Layout, Margin, RichText, ScrollArea, Ui};
use egui_phosphor::regular as icon;
use std::{
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};

/// Модели в папке приложения: без модулей зрения и продолжений разбитых файлов.
pub(super) fn scan(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![(root.to_owned(), 0)];
    while let Some((dir, depth)) = pending.pop() {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if path.is_dir() && depth < 3 {
                pending.push((path, depth + 1));
            } else if name.ends_with(".gguf")
                && !name.contains("mmproj")
                && (!name.contains("-of-") || name.contains("-00001-of-"))
            {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// Короткое имя без расширения и номера части.
pub(super) fn name(path: &str) -> String {
    let stem = Path::new(path).file_stem().unwrap_or_default().to_string_lossy().into_owned();
    match stem.find("-00001-of-") {
        Some(at) => stem[..at].to_owned(),
        None => stem,
    }
}

impl App {
    pub(super) fn header(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("header")
            .show_separator_line(false)
            .frame(Frame::new().fill(theme::c().back).inner_margin(Margin::symmetric(14, 10)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if self.settings.model_path.is_empty() {
                        if theme::quiet(ui, format!("Выбрать модель  {}", icon::CARET_DOWN), "").clicked() {
                            self.page = Page::Models;
                        }
                        return;
                    }
                    let color = match &self.agent.host.status {
                        Status::Off => theme::c().weak,
                        Status::Loading(..) => theme::c().warn,
                        Status::Ready(_) => theme::c().good,
                        Status::Failed(_) => theme::c().bad,
                    };
                    ui.add_space(4.);
                    theme::dot(ui, color);
                    let label = format!("{}  {}", name(&self.settings.model_path), icon::CARET_DOWN);
                    let button = theme::quiet(ui, RichText::new(label).size(15.), "");
                    egui::Popup::menu(&button)
                        .width(330.)
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                        .show(|ui| self.model_menu(ui));
                    match &self.agent.host.status {
                        Status::Loading(label, part) => {
                            let part = part.map_or(String::new(), |p| format!(" · {:.0}%", p * 100.));
                            ui.label(theme::weak(format!("{label}{part}")));
                        }
                        // Модель включается сама, поэтому о неудаче говорим сразу.
                        Status::Failed(error) => {
                            ui.add(egui::Label::new(theme::weak(error)).truncate()).on_hover_text(error);
                        }
                        Status::Ready(ready) if ready.spills.is_some() => {
                            ui.label(theme::weak("часть считает процессор"));
                        }
                        _ => (),
                    }
                });
            });
    }

    fn model_menu(&mut self, ui: &mut Ui) {
        Frame::new().inner_margin(Margin::same(8)).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.;
            match self.agent.host.status.clone() {
                Status::Off => {
                    ui.label("Выключена, память свободна");
                    ui.label(theme::weak("Включится сама с первым сообщением."));
                }
                Status::Loading(label, _) => {
                    ui.label(label);
                }
                Status::Ready(ready) => {
                    let place = if ready.gpu { "на видеокарте" } else { "на процессоре" };
                    let sight = if ready.vision { "видит картинки" } else { "без зрения" };
                    ui.label(format!("Работает {place}, {sight}"));
                    if let Some(part) = ready.spills {
                        let mut text = format!("На видеокарте {part}% модели, остальное считает процессор. Поэтому он загружен полностью, а видеокарта его ждёт.");
                        let better = &catalog::ITEMS[catalog::recommended(&self.usage)];
                        if self.model_size().is_some_and(|size| size > better.gigabytes()) {
                            text.push_str(&format!(" «{}» поместится целиком и ответит быстрее.", better.title));
                        }
                        // Меню растягивает строки по ширине, для абзаца это лишнее.
                        ui.vertical(|ui| ui.label(theme::weak(text)));
                    }
                    let words = ready.ctx * 6 / 10 / 1000;
                    let speed = if self.agent.speed > 0. {
                        format!(" · {:.0} токенов в секунду", self.agent.speed)
                    } else {
                        String::new()
                    };
                    ui.label(theme::weak(format!("Помнит около {words} тысяч слов{speed}")));
                }
                Status::Failed(error) => {
                    ui.label(RichText::new(error).color(theme::c().bad));
                    if ui.link("Открыть журнал").clicked() {
                        self.report(|_| crate::platform::open_path(&crate::paths::log()));
                    }
                }
            }
            let u = &self.usage;
            if self.agent.host.running() {
                let mut line = format!("Память {:.0} из {:.0} ГБ", u.ram_used_gib, u.ram_total_gib);
                if let (Some(used), Some(total)) = (u.vram_used_gib, u.vram_total_gib) {
                    line.push_str(&format!(" · видеокарта {used:.0} из {total:.0} ГБ"));
                }
                ui.label(theme::weak(line));
            }
            ui.horizontal(|ui| {
                if self.agent.host.running() {
                    if ui.button(format!("{}  Выключить", icon::POWER)).clicked() {
                        self.halt("Модель выключили");
                        self.agent.host.stop();
                    }
                } else if ui.button(format!("{}  Включить", icon::POWER)).clicked() {
                    self.start_model();
                }
            });
        });
        ui.separator();
        let mut chosen = None;
        for path in &self.found {
            let text = path.to_string_lossy();
            let current = *text == self.settings.model_path;
            // Одинаковые файлы из разных папок различаются только папкой.
            let mut label = name(&text);
            let twins = self.found.iter().filter(|p| name(&p.to_string_lossy()) == label).count();
            if twins > 1
                && let Some(folder) = path.parent().and_then(Path::file_name)
            {
                label = folder.to_string_lossy().into_owned();
            }
            let button = egui::Button::new(label)
                .truncate()
                .fill(if current { theme::c().hover } else { egui::Color32::TRANSPARENT })
                .right_text(if current { icon::CHECK } else { "" });
            if ui.add_sized([ui.available_width(), 32.], button).clicked() {
                chosen = Some(path.clone());
            }
        }
        if let Some(path) = chosen {
            self.choose_model(&path);
            ui.close();
        }
        if ui
            .add_sized(
                [ui.available_width(), 32.],
                egui::Button::new(format!("{}  Другая модель", icon::PLUS))
                    .fill(egui::Color32::TRANSPARENT)
                    .right_text(""),
            )
            .clicked()
        {
            self.page = Page::Models;
            ui.close();
        }
    }

    pub(super) fn models_page(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().frame(Frame::new().fill(theme::c().back)).show(ctx, |ui| {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.add_space(48.);
                theme::column(ui, |ui| {
                    ui.label(theme::title("Выберите модель", 26.));
                    ui.label(theme::weak(
                        "Скачается один раз и будет работать без интернета. Всё хранится в папке приложения.",
                    ));
                    ui.add_space(14.);
                    let best = catalog::recommended(&self.usage);
                    // Подходящая этому компьютеру стоит первой.
                    let order = [best].into_iter().chain((0..3).filter(|i| *i != best));
                    for index in order {
                        self.offer(ui, index, index == best);
                        ui.add_space(2.);
                    }
                    ui.add_space(14.);
                    ui.horizontal(|ui| {
                        ui.label("Уже есть модель в формате GGUF?");
                        if ui.button(format!("{}  Выбрать файл", icon::FOLDER_OPEN)).clicked() {
                            self.pick(ui.ctx(), Kind::PickModel);
                        }
                    });
                    if let Some(text) = &self.notice {
                        ui.add_space(8.);
                        ui.label(RichText::new(text).color(theme::c().bad));
                    }
                    ui.add_space(40.);
                });
            });
        });
    }

    fn offer(&mut self, ui: &mut Ui, index: usize, best: bool) {
        let item = &catalog::ITEMS[index];
        theme::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let mine = self.job.as_ref().is_some_and(|j| j.kind == Kind::Model(index));
                    if mine {
                        if theme::second(ui, "Остановить").clicked()
                            && let Some(job) = &self.job
                        {
                            job.stop.store(true, Ordering::Release);
                        }
                    } else if item.installed() {
                        if theme::second(ui, "Выбрать").clicked() {
                            self.choose_model(&item.path());
                        }
                    } else {
                        let text = format!("Скачать {:.1} ГБ", item.gigabytes());
                        let clicked = ui
                            .add_enabled_ui(self.job.is_none(), |ui| {
                                if best {
                                    theme::primary(ui, &text).clicked()
                                } else {
                                    theme::second(ui, &text).clicked()
                                }
                            })
                            .inner;
                        if clicked {
                            self.notice = None;
                            self.spawn(ui.ctx(), Kind::Model(index), move |out, stop| {
                                catalog::ITEMS[index].install(out, stop).map(Some)
                            });
                        }
                    }
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 3.;
                        ui.horizontal(|ui| {
                            ui.label(theme::title(item.title, 17.));
                            if best {
                                ui.label(RichText::new("подходит этому компьютеру").size(12.5).color(theme::c().good));
                            }
                        });
                        ui.label(theme::weak(item.about));
                    });
                });
            });
            if let Some(job) = self.job.as_ref().filter(|j| j.kind == Kind::Model(index)) {
                ui.add_space(4.);
                ui.add(
                    egui::ProgressBar::new(job.part.unwrap_or(0.))
                        .desired_height(6.)
                        .fill(theme::c().good),
                );
                ui.label(theme::weak(format!(
                    "{} · приложение можно закрыть, потом загрузка продолжится с этого места",
                    if job.label.is_empty() { "Подключаюсь" } else { &job.label }
                )));
            }
        });
    }

    /// Что сейчас выбрано, для страницы настроек.
    pub(super) fn model_size(&self) -> Option<f64> {
        model::inspect(&self.settings.model_path).ok().map(|m| m.gib)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_skips_projectors_and_later_shards() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        for file in ["m.gguf", "a/x-00001-of-00002.gguf", "a/x-00002-of-00002.gguf", "a/b/mmproj-F16.gguf", "a/t.gguf.part"] {
            std::fs::write(dir.join(file), b"").unwrap();
        }
        assert_eq!(scan(&dir), [dir.join("a/x-00001-of-00002.gguf"), dir.join("m.gguf")]);
        assert_eq!(name("D/x-00001-of-00002.gguf"), "x");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
