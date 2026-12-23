use super::{App, Kind, Page, theme};
use crate::{
    catalog,
    desk::models::{brief, name},
    host::Status,
    model,
};
use egui::{Align, Frame, Layout, Margin, Popup, RichText, ScrollArea, Ui};
use egui_phosphor::regular as icon;
use std::{path::Path, sync::atomic::Ordering};

impl App {
    pub(super) fn model_button(&mut self, ui: &mut Ui) {
        if self.desk.settings.model_path.is_empty() {
            if theme::quiet(ui, format!("Выбрать модель  {}", icon::CARET_DOWN), "").clicked() {
                self.page = Page::Models;
            }
            return;
        }
        let color = match &self.desk.agent.host.status {
            Status::Off => theme::c().weak,
            Status::Loading(..) => theme::c().warn,
            Status::Ready(_) => theme::c().good,
            Status::Failed(_) => theme::c().bad,
        };
        let label = format!("{}  {}", brief(&name(&self.desk.settings.model_path)), icon::CARET_DOWN);
        let button = theme::quiet(ui, label, "");
        theme::dot(ui, color);
        Popup::menu(&button)
            .width(330.)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| self.model_menu(ui));
    }

    pub(super) fn model_status(&self, ui: &mut Ui) {
        let (text, color) = match &self.desk.agent.host.status {
            Status::Loading(label, part) => {
                let part = part.map_or(String::new(), |p| format!(" · {:.0}%", p * 100.));
                (format!("{label}{part}"), theme::c().weak)
            }
            Status::Failed(error) => (error.clone(), theme::c().bad),
            Status::Ready(ready) if ready.spills.is_some() => {
                ("Часть модели считает процессор".to_owned(), theme::c().weak)
            }
            _ => return,
        };
        let label = RichText::new(&text).size(12.5).color(color);
        ui.add(egui::Label::new(label).truncate()).on_hover_text(text);
    }

    fn model_menu(&mut self, ui: &mut Ui) {
        Frame::new().inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.;
            match self.desk.agent.host.status.clone() {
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
                        if self.model_size().is_some_and(|size| size > better.builds[0].gigabytes()) {
                            text.push_str(&format!(" «{}» поместится целиком и ответит быстрее.", better.title));
                        }
                        ui.vertical(|ui| ui.label(theme::weak(text)));
                    }
                    let words = ready.ctx * 6 / 10 / 1000;
                    let speed = if self.desk.agent.speed > 0. {
                        format!(" · {:.0} токенов в секунду", self.desk.agent.speed)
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
            if self.desk.agent.host.running() {
                let mut line = format!("Память {:.0} из {:.0} ГБ", u.ram_used_gib, u.ram_total_gib);
                if let (Some(used), Some(total)) = (u.vram_used_gib, u.vram_total_gib) {
                    line.push_str(&format!(" · видеокарта {used:.0} из {total:.0} ГБ"));
                }
                ui.label(theme::weak(line));
            }
            ui.horizontal(|ui| {
                if self.desk.agent.host.running() {
                    if theme::second(ui, format!("{}  Выключить", icon::POWER)).clicked() {
                        self.halt("Модель выключили");
                        self.desk.agent.host.stop();
                    }
                } else if theme::second(ui, format!("{}  Включить", icon::POWER)).clicked() {
                    self.desk.start_model();
                }
            });
        });
        ui.separator();
        ui.spacing_mut().item_spacing.y = 1.;
        let mut chosen = None;
        for path in &self.desk.models {
            let text = path.to_string_lossy();
            let current = *text == self.desk.settings.model_path;
            let mut label = name(&text);
            let twins = self.desk.models.iter().filter(|p| name(&p.to_string_lossy()) == label).count();
            if twins > 1
                && let Some(folder) = path.parent().and_then(Path::file_name)
            {
                label = folder.to_string_lossy().into_owned();
            }
            if theme::item(ui, icon::CPU, &label, "", current) {
                chosen = Some(path.clone());
            }
        }
        if let Some(path) = chosen {
            self.choose_model(&path);
            ui.close();
        }
        if theme::item(ui, icon::PLUS, "Другая модель", "", false) {
            self.page = Page::Models;
            ui.close();
        }
    }

    pub(super) fn models_page(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().frame(Frame::new().fill(theme::c().back)).show(ctx, |ui| {
            self.appear(ui);
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.add_space(34.);
                theme::column(ui, |ui| {
                    ui.label(theme::headline("Выберите модель", 28.));
                    ui.label(theme::weak(
                        "Скачается один раз и будет работать без интернета. Всё хранится в папке приложения.",
                    ));
                    ui.label(theme::weak(
                        "«Без цензуры» — та же модель, но без отказов. Опасные действия приложение всё равно спросит.",
                    ));
                    ui.add_space(14.);
                    let best = catalog::recommended(&self.usage);
                    let order = [best].into_iter().chain((0..3).filter(|i| *i != best));
                    for index in order {
                        self.offer(ui, index, index == best);
                        ui.add_space(2.);
                    }
                    ui.add_space(14.);
                    ui.horizontal(|ui| {
                        ui.label("Уже есть модель в формате GGUF?");
                        if theme::second(ui, format!("{}  Выбрать файл", icon::FOLDER_OPEN)).clicked() {
                            self.pick(ui.ctx(), Kind::PickModel);
                        }
                    });
                    ui.add_space(6.);
                    self.own_models(ui);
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
            ui.spacing_mut().item_spacing.y = 3.;
            ui.horizontal(|ui| {
                ui.label(theme::title(item.title, 17.));
                if best {
                    ui.label(RichText::new("подходит этому компьютеру").size(12.5).color(theme::c().good));
                }
            });
            ui.label(theme::weak(item.about));
            ui.add_space(6.);
            ui.horizontal(|ui| {
                self.build(ui, index, 0, best);
                self.build(ui, index, 1, false);
            });
            let mine = |job: &&super::Job| matches!(job.kind, Kind::Model(i, _) if i == index);
            if let Some(job) = self.job.as_ref().filter(mine) {
                ui.add_space(6.);
                theme::progress(ui, item.title, job.part.unwrap_or(0.), f32::INFINITY);
                ui.label(theme::weak(format!(
                    "{} · приложение можно закрыть, потом загрузка продолжится с этого места",
                    if job.label.is_empty() { "Подключаюсь" } else { &job.label }
                )));
            }
        });
    }

    fn build(&mut self, ui: &mut Ui, index: usize, which: usize, best: bool) {
        let build = &catalog::ITEMS[index].builds[which];
        let kind = Kind::Model(index, which);
        if let Some(job) = self.job.as_ref().filter(|job| job.kind == kind) {
            if theme::second(ui, "Остановить").clicked() {
                job.stop.store(true, Ordering::Release);
            }
            return;
        }
        let free = which == 1;
        if let Some(path) = build.place(&self.desk.models) {
            let chosen = path.to_string_lossy() == self.desk.settings.model_path;
            let text = match (chosen, free) {
                (true, false) => "Выбрана",
                (true, true) => "Выбрана без цензуры",
                (false, false) => "Выбрать",
                (false, true) => "Выбрать без цензуры",
            };
            if ui.add_enabled_ui(!chosen, |ui| theme::second(ui, text).clicked()).inner {
                self.choose_model(&path);
            }
            return;
        }
        let size = build.gigabytes();
        let text = if free { format!("Без цензуры {size:.1} ГБ") } else { format!("Скачать {size:.1} ГБ") };
        let clicked = ui
            .add_enabled_ui(self.job.is_none(), |ui| {
                if best { theme::primary(ui, &text).clicked() } else { theme::second(ui, text).clicked() }
            })
            .inner;
        if clicked {
            self.notice = None;
            self.spawn(ui.ctx(), kind, move |out, stop| build.install(out, stop).map(Some));
        }
    }

    /// Файлы, которые пользователь показал сам. Диск с ними могли отключить, поэтому список не чистится сам.
    fn own_models(&mut self, ui: &mut Ui) {
        for path in self.desk.settings.models.clone() {
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if theme::quiet(ui, icon::X, "Убрать из списка. Файл останется на диске").clicked() {
                        self.desk.forget_model(&path);
                    }
                    let chosen = path == self.desk.settings.model_path;
                    let text = if chosen { "Выбрана" } else { "Выбрать" };
                    if ui.add_enabled_ui(!chosen, |ui| theme::second(ui, text).clicked()).inner {
                        if Path::new(&path).is_file() {
                            self.choose_model(Path::new(&path));
                        } else {
                            self.notice = Some(format!("Файла нет на месте: {path}. Если он на другом диске, подключите его"));
                        }
                    }
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 1.;
                        ui.label(brief(&name(&path)));
                        ui.add(egui::Label::new(theme::weak(&path)).truncate()).on_hover_text(&path);
                    });
                });
            });
        }
    }

    pub(super) fn model_size(&self) -> Option<f64> {
        model::inspect(&self.desk.settings.model_path).ok().map(|m| m.gib)
    }
}
