use super::{App, theme};
use crate::{
    hub::{Hub, Kind},
    paths, platform,
    plugins::{CATALOG, Order, Plugin},
};
use egui::{
    Align, CornerRadius, Frame, Layout, Margin, Popup, RichText, ScrollArea, Sense, Ui, vec2,
};
use egui_phosphor::regular as icon;

const MORE: &str = "https://github.com/topics/agent-skills";

enum Act {
    Install(usize),
    Update(usize),
    Remove(usize),
    Folder(usize),
    Page(String),
    Save(usize),
    Try(String),
    Links,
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

pub(super) fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(20.);
    ui.label(theme::title(text, 16.));
    ui.add_space(4.);
}

pub(super) fn entry(ui: &mut Ui, id: &str, about: impl FnOnce(&mut Ui), side: impl FnOnce(&mut Ui)) {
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
    pub(super) fn plugins_page(&mut self, hub: &mut Hub, ctx: &egui::Context) {
        egui::CentralPanel::default().frame(Frame::new().fill(theme::c().back)).show(ctx, |ui| {
            self.appear(hub, ui);
            ScrollArea::vertical().id_salt("plugins").auto_shrink(false).show(ui, |ui| {
                ui.add_space(34.);
                theme::column(ui, |ui| self.plugins_body(hub, ui));
                ui.add_space(40.);
            });
        });
    }

    fn plugins_body(&mut self, hub: &mut Hub, ui: &mut Ui) {
        ui.label(theme::headline("Плагины", 28.));
        ui.label(theme::weak(
            "Плагин учит модель новому делу. Она берёт нужный навык сама, а вы можете вызвать его через / в поле ввода.",
        ));
        if let Some(text) = &hub.notice {
            ui.add_space(8.);
            ui.label(RichText::new(text).color(theme::c().bad));
        }
        self.own_skills(hub, ui);
        let mut act = None;
        if !hub.plugins.is_empty() {
            heading(ui, "Установлены");
            for index in 0..hub.plugins.len() {
                self.mine(hub, ui, index, &mut act);
                ui.add_space(4.);
            }
        }
        let offers: Vec<_> = (0..CATALOG.len())
            .filter(|i| hub.plugins.iter().all(|plugin| plugin.id != CATALOG[*i].id))
            .collect();
        if !offers.is_empty() {
            heading(ui, "Можно добавить");
            theme::card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                for (row, index) in offers.into_iter().enumerate() {
                    if row > 0 {
                        ui.separator();
                    }
                    self.offered(hub, ui, index, &mut act);
                }
            });
        }
        self.link_field(hub, ui);
        if let Some(act) = act {
            self.manage(hub, ui.ctx(), act);
        }
    }

    fn mine(&mut self, hub: &mut Hub, ui: &mut Ui, index: usize, act: &mut Option<Act>) {
        let busy = hub.jobs.get(Kind::Plugin(None)).is_some();
        let servers = hub.desk.agent.servers.list();
        let plugin = &mut hub.plugins[index];
        let own = |view: &&crate::mcp::View| view.plugin.as_ref() == Some(&plugin.name);
        let servers = servers.iter().filter(own).count();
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
            if !plugin.skills.is_empty() {
                skills(ui, index, plugin, act);
            }
            if servers > 0 && ui.link("Есть сервер MCP, он включается в «Подключениях»").clicked() {
                *act = Some(Act::Links);
            }
        });
    }

    fn offered(&self, hub: &Hub, ui: &mut Ui, index: usize, act: &mut Option<Act>) {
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
                if let Some(job) = hub.jobs.get(Kind::Plugin(Some(index))) {
                    if theme::second(ui, "Остановить").clicked() {
                        job.stop();
                    }
                    ui.label(theme::weak(job.label()));
                } else if theme::second(ui, "Добавить").clicked() {
                    *act = Some(Act::Install(index));
                }
            },
        );
    }

    fn link_field(&mut self, hub: &mut Hub, ui: &mut Ui) {
        heading(ui, "Свой плагин");
        ui.label(theme::weak(
            "Подходят плагины для Claude и Codex с навыками SKILL.md и серверами MCP. Вставьте ссылку на GitHub.",
        ));
        ui.add_space(4.);
        let loading = hub.jobs.get(Kind::Plugin(None)).map(|job| job.label().to_owned());
        ui.horizontal(|ui| {
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.link)
                    .hint_text(RichText::new("github.com/автор/плагин").color(theme::c().weak))
                    .desired_width((ui.available_width() - 130.).max(120.))
                    .margin(Margin::symmetric(10, 8)),
            );
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            match hub.jobs.get(Kind::Plugin(None)) {
                Some(job) => {
                    if theme::second(ui, "Остановить").clicked() {
                        job.stop();
                    }
                }
                None => {
                    let add = theme::second(ui, "Добавить").clicked() || enter;
                    if add && !self.link.trim().is_empty() {
                        hub.notice = None;
                        match Order::link(&self.link) {
                            Ok(order) => {
                                hub.install_plugin(order, None);
                                self.link.clear();
                            }
                            Err(e) => hub.notice = Some(format!("{e:#}")),
                        }
                    }
                }
            }
        });
        if let Some(label) = loading {
            ui.label(theme::weak(format!("Скачиваю · {label}")));
        }
        ui.add_space(6.);
        ui.label(theme::weak(
            "В плагине чужие инструкции и скрипты, поэтому берите те, чьему автору доверяете. Перед запуском каждого скрипта приложение спросит вас, даже в режиме «Сам». Сервер MCP из плагина не запустится, пока вы не включите его сами. Хуки из плагинов не работают.",
        ));
        if ui.link("Найти ещё на GitHub").clicked() {
            ui.ctx().open_url(egui::OpenUrl::new_tab(MORE));
        }
    }

    fn manage(&mut self, hub: &mut Hub, ctx: &egui::Context, act: Act) {
        hub.notice = None;
        let root = paths::plugins();
        match act {
            Act::Install(index) => hub.install_plugin(Order::offer(index), Some(index)),
            Act::Update(index) => match Order::again(&hub.plugins[index]) {
                Ok(order) => hub.install_plugin(order, None),
                Err(e) => hub.notice = Some(format!("{e:#}")),
            },
            Act::Remove(index) => {
                let result = hub.plugins[index].remove(&root);
                hub.report(|_| result);
                hub.refresh_plugins();
            }
            Act::Folder(index) => {
                let folder = root.join(&hub.plugins[index].id);
                hub.report(|_| platform::open_path(&folder));
            }
            Act::Page(url) => ctx.open_url(egui::OpenUrl::new_tab(url)),
            Act::Save(index) => {
                let result = hub.plugins[index].save(&root);
                hub.report(|_| result);
                hub.share_plugins();
            }
            Act::Links => {
                self.open_settings(hub);
                self.tab = super::Tab::Links;
            }
            Act::Try(name) => {
                self.page = super::Page::Chat;
                self.write(hub, ctx, format!("/{name} "));
            }
        }
    }
}

fn options(ui: &mut Ui, index: usize, plugin: &Plugin, act: &mut Option<Act>) {
    ui.spacing_mut().item_spacing.y = 1.;
    for (mark, name, choice) in [
        (icon::ARROW_CLOCKWISE, "Скачать заново", Act::Update(index)),
        (icon::FOLDER_OPEN, "Открыть папку", Act::Folder(index)),
        (icon::GITHUB_LOGO, "Страница на GitHub", Act::Page(plugin.source.clone())),
    ] {
        if theme::item(ui, mark, name, "", false) {
            *act = Some(choice);
            ui.close();
        }
    }
    if theme::danger(ui, icon::TRASH, "Удалить") {
        *act = Some(Act::Remove(index));
        ui.close();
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
