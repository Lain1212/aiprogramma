use super::{App, jobs::Kind, theme};
use crate::{
    paths, platform,
    plugins::{self, CATALOG, Order, Plugin},
};
use egui::{
    Align, CornerRadius, Frame, Layout, Margin, Popup, RichText, ScrollArea, Sense, Ui, vec2,
};
use egui_phosphor::regular as icon;
use std::sync::atomic::Ordering;

const MORE: &str = "https://github.com/topics/agent-skills";

enum Act {
    Install(usize),
    Update(usize),
    Remove(usize),
    Folder(usize),
    Page(String),
    Save(usize),
    Try(String),
}

fn logo(id: &str) -> &'static str {
    match id {
        id if id.contains("design") || id.contains("site") => icon::PAINT_BRUSH,
        id if id.contains("unity") => icon::GAME_CONTROLLER,
        id if id.contains("blender") => icon::CUBE,
        id if id.contains("excel") || id.contains("xlsx") => icon::TABLE,
        id if id.contains("pdf") => icon::FILE_PDF,
        id if id.contains("word") || id.contains("docx") => icon::FILE_DOC,
        id if id.contains("debug") => icon::BUG,
        id if id.contains("test") => icon::FLASK,
        id if id.contains("security") => icon::SHIELD_CHECK,
        _ => icon::PUZZLE_PIECE,
    }
}

fn tile(ui: &mut Ui, id: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(38., 38.), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(9), theme::c().hover);
    let font = egui::FontId::proportional(20.);
    let color = theme::c().text;
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, logo(id), font, color);
}

fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(20.);
    ui.label(theme::title(text, 16.));
    ui.add_space(4.);
}

fn entry(ui: &mut Ui, id: &str, about: impl FnOnce(&mut Ui), side: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.;
        tile(ui, id);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.;
            side(ui);
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 3.;
                about(ui);
            });
        });
    });
}

impl App {
    pub(super) fn plugins_page(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().frame(Frame::new().fill(theme::c().back)).show(ctx, |ui| {
            ScrollArea::vertical().id_salt("plugins").auto_shrink(false).show(ui, |ui| {
                ui.add_space(34.);
                theme::column(ui, |ui| self.plugins_body(ui));
                ui.add_space(40.);
            });
        });
    }

    fn plugins_body(&mut self, ui: &mut Ui) {
        ui.label(theme::headline("Плагины", 28.));
        ui.label(theme::weak(
            "Плагин учит модель новому делу. Она берёт нужный навык сама, а вы можете вызвать его через / в поле ввода.",
        ));
        if let Some(text) = &self.notice {
            ui.add_space(8.);
            ui.label(RichText::new(text).color(theme::c().bad));
        }
        let mut act = None;
        if !self.plugins.is_empty() {
            heading(ui, "Установлены");
            for index in 0..self.plugins.len() {
                self.mine(ui, index, &mut act);
                ui.add_space(4.);
            }
        }
        let offers: Vec<_> = (0..CATALOG.len())
            .filter(|i| self.plugins.iter().all(|plugin| plugin.id != CATALOG[*i].id))
            .collect();
        if !offers.is_empty() {
            heading(ui, "Можно добавить");
            theme::card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                for (row, index) in offers.into_iter().enumerate() {
                    if row > 0 {
                        ui.separator();
                    }
                    self.offered(ui, index, &mut act);
                }
            });
        }
        self.link_field(ui);
        if let Some(act) = act {
            self.manage(ui.ctx(), act);
        }
    }

    fn mine(&mut self, ui: &mut Ui, index: usize, act: &mut Option<Act>) {
        let busy = self.job.as_ref().is_some_and(|job| job.kind == Kind::Plugin(None));
        let plugin = &mut self.plugins[index];
        theme::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            let (name, about) = (plugin.name.clone(), plugin.about.clone());
            let (id, outdated) = (plugin.id.clone(), plugin.outdated());
            let mut on = plugin.on;
            entry(
                ui,
                &id,
                |ui| {
                    ui.label(theme::title(&name, 15.));
                    ui.add(egui::Label::new(theme::weak(&about)).truncate());
                },
                |ui| {
                    if theme::toggle(ui, &mut on, &name).clicked() {
                        *act = Some(Act::Save(index));
                    }
                    let more = theme::quiet(ui, RichText::new(icon::DOTS_THREE).size(18.), "");
                    Popup::menu(&more).show(|ui| {
                        ui.set_width(210.);
                        options(ui, index, plugin, act);
                    });
                    if outdated && !busy && theme::second(ui, "Обновить").clicked() {
                        *act = Some(Act::Update(index));
                    }
                },
            );
            plugin.on = on;
            skills(ui, index, plugin, act);
        });
    }

    fn offered(&mut self, ui: &mut Ui, index: usize, act: &mut Option<Act>) {
        let offer = &CATALOG[index];
        entry(
            ui,
            offer.id,
            |ui| {
                ui.horizontal(|ui| {
                    ui.label(theme::title(offer.name, 15.));
                    if !offer.needs.is_empty() {
                        ui.label(theme::weak(offer.needs).size(12.5));
                    }
                });
                ui.add(egui::Label::new(theme::weak(offer.about)).wrap());
            },
            |ui| {
                let mine = self.job.as_ref().filter(|job| job.kind == Kind::Plugin(Some(index)));
                if let Some(job) = mine {
                    if theme::second(ui, "Остановить").clicked() {
                        job.stop.store(true, Ordering::Release);
                    }
                    ui.label(theme::weak(&job.label));
                } else {
                    let free = self.job.is_none();
                    let add = ui.add_enabled_ui(free, |ui| theme::second(ui, "Добавить"));
                    if add.inner.clicked() {
                        *act = Some(Act::Install(index));
                    }
                }
            },
        );
    }

    fn link_field(&mut self, ui: &mut Ui) {
        heading(ui, "Свой плагин");
        ui.label(theme::weak(
            "Подходят плагины для Claude и Codex с навыками SKILL.md. Вставьте ссылку на GitHub.",
        ));
        ui.add_space(4.);
        let loading = self
            .job
            .as_ref()
            .filter(|job| job.kind == Kind::Plugin(None))
            .map(|job| (job.label.clone(), job.stop.clone()));
        ui.horizontal(|ui| {
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.link)
                    .hint_text(RichText::new("github.com/автор/плагин").color(theme::c().weak))
                    .desired_width((ui.available_width() - 130.).max(120.))
                    .margin(Margin::symmetric(10, 8)),
            );
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            match &loading {
                Some((_, stop)) => {
                    if theme::second(ui, "Остановить").clicked() {
                        stop.store(true, Ordering::Release);
                    }
                }
                None => {
                    let add = theme::second(ui, "Добавить").clicked() || enter;
                    if add && !self.link.trim().is_empty() {
                        self.notice = None;
                        match Order::link(&self.link) {
                            Ok(order) => self.install_plugin(ui.ctx(), order, None),
                            Err(e) => self.notice = Some(format!("{e:#}")),
                        }
                    }
                }
            }
        });
        if let Some((label, _)) = loading {
            let label = if label.is_empty() { "Подключаюсь".to_owned() } else { label };
            ui.label(theme::weak(format!("Скачиваю · {label}")));
        }
        ui.add_space(6.);
        ui.label(theme::weak(
            "В плагине чужие инструкции и скрипты, поэтому берите те, чьему автору доверяете. Перед запуском каждого скрипта приложение спросит вас, даже в режиме «Сам». MCP-серверы и хуки из плагинов пока не работают.",
        ));
        if ui.link("Найти ещё на GitHub").clicked() {
            ui.ctx().open_url(egui::OpenUrl::new_tab(MORE));
        }
    }

    fn manage(&mut self, ctx: &egui::Context, act: Act) {
        self.notice = None;
        let root = paths::plugins();
        match act {
            Act::Install(index) => self.install_plugin(ctx, Order::offer(index), Some(index)),
            Act::Update(index) => match Order::again(&self.plugins[index]) {
                Ok(order) => self.install_plugin(ctx, order, None),
                Err(e) => self.notice = Some(format!("{e:#}")),
            },
            Act::Remove(index) => {
                let result = self.plugins[index].remove(&root);
                self.report(|_| result);
                self.refresh_plugins();
            }
            Act::Folder(index) => {
                let folder = root.join(&self.plugins[index].id);
                self.report(|_| platform::open_path(&folder));
            }
            Act::Page(url) => ctx.open_url(egui::OpenUrl::new_tab(url)),
            Act::Save(index) => {
                let result = self.plugins[index].save(&root);
                self.report(|_| result);
                self.skills = plugins::enabled(&self.plugins);
            }
            Act::Try(name) => {
                self.page = super::Page::Chat;
                self.write(ctx, format!("/{name} "));
            }
        }
    }

    pub(super) fn refresh_plugins(&mut self) {
        self.plugins = plugins::installed(&paths::plugins());
        self.skills = plugins::enabled(&self.plugins);
    }
}

fn options(ui: &mut Ui, index: usize, plugin: &Plugin, act: &mut Option<Act>) {
    for (mark, name, choice) in [
        (icon::ARROW_CLOCKWISE, "Скачать заново", Act::Update(index)),
        (icon::FOLDER_OPEN, "Открыть папку", Act::Folder(index)),
        (icon::GITHUB_LOGO, "Страница на GitHub", Act::Page(plugin.source.clone())),
        (icon::TRASH, "Удалить", Act::Remove(index)),
    ] {
        let button = egui::Button::new(format!("{mark}  {name}"))
            .fill(egui::Color32::TRANSPARENT)
            .right_text("");
        if ui.add_sized([ui.available_width(), 32.], button).clicked() {
            *act = Some(choice);
            ui.close();
        }
    }
}

fn skills(ui: &mut Ui, index: usize, plugin: &mut Plugin, act: &mut Option<Act>) {
    let on = plugin.skills.iter().filter(|skill| skill.on).count();
    let title = match plugin.skills.len() {
        1 => "Навык".to_owned(),
        all => format!("Навыки: включено {on} из {all}"),
    };
    let several = plugin.skills.len() > 1;
    let header = |ui: &mut Ui| theme::caption(ui, theme::weak(title));
    let name = format!("skills {}", plugin.id);
    ui.add_space(2.);
    theme::unfold(ui, &name, false, header, |ui| {
        ui.spacing_mut().item_spacing.y = 10.;
        ui.add_space(4.);
        for skill in &mut plugin.skills {
            let about = crate::text::clip(&skill.about, 160);
            if several {
                if theme::switch(ui, &mut skill.on, &skill.name, &about) {
                    *act = Some(Act::Save(index));
                }
            } else {
                ui.horizontal(|ui| {
                    if ui.link(format!("/{}", skill.name)).clicked() {
                        *act = Some(Act::Try(skill.name.clone()));
                    }
                    ui.add(egui::Label::new(theme::weak(&about)).truncate());
                });
            }
        }
        if several && on > 12 {
            ui.label(theme::weak("Чем больше навыков включено, тем дольше модель читает их перед работой."));
        }
    });
}
