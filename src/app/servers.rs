use super::{App, settings::section, theme};
use crate::{
    hub::Hub,
    mcp::{Stage, View},
    paths, platform,
};
use egui::{Align, Label, Layout, Popup, RichText, Ui};
use egui_phosphor::regular as icon;

const HINT: &str = "{\n  \"mcpServers\": {\n    \"unityMCP\": { \"url\": \"http://localhost:8080/mcp\" }\n  }\n}";

/// На что нужно согласие пользователя.
pub(super) enum Ask {
    Remove(String),
    /// Имя сервера из плагина и вопрос с полной командой.
    Start(String, String),
}

enum Act {
    Switch(String, bool),
    Trust(String, bool),
    Allow(String, String, bool),
    Restart(String),
    Ask(Ask),
}

fn tools(count: usize) -> String {
    let word = match (count % 10, count % 100) {
        (1, rest) if rest != 11 => "инструмент",
        (2..=4, rest) if !(12..=14).contains(&rest) => "инструмента",
        _ => "инструментов",
    };
    format!("{count} {word}")
}

impl App {
    pub(super) fn links_tab(&mut self, hub: &mut Hub, ui: &mut Ui) {
        let about = "Сервер MCP даёт помощнику инструменты другой программы, например Unity. Вставьте то, что написано в его инструкции: кусок с mcpServers, команду или адрес.";
        section(ui, "Новое подключение", about, |ui| {
            theme::notes(ui, "server", &mut self.server, HINT);
            ui.add_space(4.);
            let filled = !self.server.trim().is_empty();
            let add = ui.add_enabled_ui(filled, |ui| theme::primary(ui, "Подключить").clicked()).inner;
            if add {
                hub.notice = None;
                match hub.desk.agent.servers.add(&self.server) {
                    Ok(()) => self.server.clear(),
                    Err(e) => hub.notice = Some(format!("{e:#}")),
                }
            }
            ui.add_space(4.);
            ui.label(theme::weak("Сервер — чужая программа, которая работает на вашем компьютере. Подключайте те, чьему автору доверяете."));
        });
        if let Some(trouble) = hub.desk.agent.servers.trouble() {
            ui.add_space(18.);
            ui.label(RichText::new(trouble).color(theme::c().bad));
            if theme::second(ui, format!("{}  Открыть папку", icon::FOLDER_OPEN)).clicked() {
                hub.report(|_| platform::open_path(&paths::data()));
            }
        }
        let list = hub.desk.agent.servers.list();
        let mut act = None;
        if !list.is_empty() {
            section(ui, "Подключения", "", |ui| {
                for view in list.iter() {
                    card(ui, view, &mut act);
                    ui.add_space(4.);
                }
            });
        }
        if let Some(act) = act {
            hub.notice = None;
            self.carry_out(hub, act);
        }
        self.agree(hub, ui.ctx());
    }

    fn carry_out(&mut self, hub: &mut Hub, act: Act) {
        let servers = hub.desk.agent.servers.clone();
        match act {
            Act::Switch(name, on) => hub.report(|_| servers.switch(&name, on)),
            Act::Trust(name, on) => hub.report(|_| servers.trust(&name, on)),
            Act::Allow(name, tool, on) => hub.report(|_| servers.allow(&name, &tool, on)),
            Act::Restart(name) => servers.restart(&name),
            Act::Ask(ask) => self.dialogs.server = Some(ask),
        }
    }

    fn agree(&mut self, hub: &mut Hub, ctx: &egui::Context) {
        let answer = match &self.dialogs.server {
            None => return,
            Some(Ask::Remove(name)) => {
                let about = format!("Помощник больше не сможет работать с «{name}». Сама программа останется.");
                theme::sure(ctx, "Удалить подключение?", &about, "Удалить")
            }
            Some(Ask::Start(_, about)) => theme::sure(ctx, "Запустить сервер из плагина?", about, "Включить"),
        };
        let Some(yes) = answer else { return };
        let servers = hub.desk.agent.servers.clone();
        match self.dialogs.server.take().filter(|_| yes) {
            Some(Ask::Remove(name)) => hub.report(|_| servers.remove(&name)),
            Some(Ask::Start(name, _)) => hub.report(|_| servers.switch(&name, true)),
            None => (),
        }
    }
}

fn card(ui: &mut Ui, view: &View, act: &mut Option<Act>) {
    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(theme::title(&view.name, 15.));
            if let Some(plugin) = &view.plugin {
                ui.label(theme::weak(format!("из плагина {plugin}")));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let mut on = view.on;
                if theme::toggle(ui, &mut on, &view.name).clicked() {
                    *act = Some(switched(view, on));
                }
                let more = theme::quiet(ui, RichText::new(icon::DOTS_THREE).size(18.), "");
                Popup::menu(&more).show(|ui| {
                    ui.set_width(210.);
                    options(ui, view, act);
                });
            });
        });
        state(ui, view);
        ui.add_space(2.);
        let on = view.tools.iter().filter(|(.., on)| *on).count();
        let title = match view.tools.len() {
            0 => "Подробнее".to_owned(),
            all => format!("Подробнее: включено {on} из {all}"),
        };
        let header = |ui: &mut Ui| theme::caption(ui, theme::weak(title));
        theme::unfold(ui, &format!("server {}", view.name), false, header, |ui| details(ui, view, act));
    });
}

/// Программу из плагина пользователь ещё не видел, поэтому сначала показывается вся команда.
fn switched(view: &View, on: bool) -> Act {
    match &view.plugin {
        Some(plugin) if on => {
            let about = format!("Плагин «{plugin}» запустит на вашем компьютере:\n\n{}", view.command);
            Act::Ask(Ask::Start(view.name.clone(), about))
        }
        _ => Act::Switch(view.name.clone(), on),
    }
}

fn state(ui: &mut Ui, view: &View) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 7.;
        let text = match &view.stage {
            Stage::Off => "Выключен".to_owned(),
            Stage::Waiting => "Ещё не подключался".to_owned(),
            Stage::Connecting => {
                theme::busy(ui);
                "Подключаюсь. Первый запуск бывает долгим: сервер скачивается".to_owned()
            }
            Stage::Ready => {
                theme::dot(ui, theme::c().good);
                format!("Подключено, {}", tools(view.tools.len()))
            }
            Stage::Failed(error) => {
                ui.add(Label::new(RichText::new(error).color(theme::c().bad)).wrap());
                return;
            }
        };
        ui.add(Label::new(theme::weak(text)).wrap());
    });
}

fn options(ui: &mut Ui, view: &View, act: &mut Option<Act>) {
    ui.spacing_mut().item_spacing.y = 1.;
    if view.on && theme::item(ui, icon::ARROW_CLOCKWISE, "Подключиться заново", "", false) {
        *act = Some(Act::Restart(view.name.clone()));
        ui.close();
    }
    if view.plugin.is_some() {
        ui.label(theme::weak("Чтобы убрать сервер, удалите его плагин."));
    } else if theme::danger(ui, icon::TRASH, "Удалить") {
        *act = Some(Act::Ask(Ask::Remove(view.name.clone())));
        ui.close();
    }
}

fn details(ui: &mut Ui, view: &View, act: &mut Option<Act>) {
    ui.spacing_mut().item_spacing.y = 10.;
    ui.add_space(4.);
    ui.add(Label::new(RichText::new(&view.command).monospace().size(12.5).color(theme::c().weak)).wrap());
    let mut trusted = view.trusted;
    let about = "Помощник будет вызывать инструменты этого сервера сам, даже те, что удаляют";
    if theme::switch(ui, &mut trusted, "Не спрашивать разрешения", about) {
        *act = Some(Act::Trust(view.name.clone(), trusted));
    }
    if !view.tools.is_empty() {
        ui.separator();
    }
    for (name, about, on) in &view.tools {
        let mut on = *on;
        if theme::switch(ui, &mut on, name, about) {
            *act = Some(Act::Allow(view.name.clone(), name.clone(), on));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_are_counted_in_plain_words() {
        let said = [1, 3, 5, 11, 12, 21, 112].map(tools);
        let want = ["1 инструмент", "3 инструмента", "5 инструментов", "11 инструментов", "12 инструментов", "21 инструмент", "112 инструментов"];
        assert_eq!(said, want);
    }

    #[test]
    fn a_server_from_a_plugin_starts_only_after_a_question() {
        let view = |plugin: Option<&str>| View {
            name: "unity".into(),
            plugin: plugin.map(Into::into),
            on: false,
            trusted: false,
            stage: Stage::Off,
            command: "npx -y чужое".into(),
            tools: Vec::new(),
        };
        assert!(matches!(switched(&view(None), true), Act::Switch(_, true)));
        let asked = switched(&view(Some("Игры")), true);
        assert!(matches!(asked, Act::Ask(Ask::Start(_, about)) if about.contains("«Игры»") && about.contains("npx -y чужое")));
        assert!(matches!(switched(&view(Some("Игры")), false), Act::Switch(_, false)));
    }
}
