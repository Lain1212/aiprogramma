use super::{App, Pick, theme};
use crate::{hub::Hub, paths, platform, storage::Project};
use egui::{Margin, RichText, Ui};
use egui_phosphor::regular as icon;
use std::path::PathBuf;

impl App {
    pub(super) fn fold(&mut self, hub: &mut Hub, id: &str) {
        if let Some(project) = hub.desk.projects.iter_mut().find(|project| project.id == id) {
            project.open = !project.open;
            hub.save_projects();
        }
    }

    pub(super) fn draft_project(&mut self, hub: &Hub, id: Option<&str>) {
        let known = hub.desk.projects.iter().find(|project| Some(&*project.id) == id);
        self.dialogs.project = Some(known.cloned().unwrap_or_else(Project::blank));
    }

    pub(super) fn open_project_folder(&mut self, hub: &mut Hub, id: &str) {
        let own = hub.desk.projects.iter().find(|p| p.id == id).map_or("", |p| &p.workspace);
        let folder = [own, &hub.desk.settings.workspace].into_iter().find(|folder| !folder.is_empty());
        let folder = folder.map_or_else(paths::desktop, PathBuf::from);
        hub.report(|_| {
            std::fs::create_dir_all(&folder)?;
            platform::open_path(&folder)
        });
    }

    pub(super) fn project_window(&mut self, hub: &mut Hub, ctx: &egui::Context) {
        let Some(mut project) = self.dialogs.project.take() else { return };
        let new = hub.desk.projects.iter().all(|known| known.id != project.id);
        let mut done = None;
        let modal = theme::window(ctx, "project", 460., |ui| {
            ui.label(theme::title(if new { "Новый проект" } else { "Проект" }, 18.));
            ui.label(theme::weak("Чаты одного дела лежат вместе. У них общие указания и папка."));
            ui.add_space(8.);
            ui.label("Название");
            let name = ui.add(
                egui::TextEdit::singleline(&mut project.name)
                    .char_limit(60)
                    .background_color(theme::c().side)
                    .hint_text(RichText::new("Например: игра про гонки").color(theme::c().weak))
                    .desired_width(f32::INFINITY)
                    .margin(Margin::symmetric(10, 8)),
            );
            if new && ui.memory(|m| m.focused().is_none()) && project.name.is_empty() {
                name.request_focus();
            }
            let enter = name.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.add_space(6.);
            ui.label("Указания");
            let hint = "Что помощник должен знать и как отвечать в каждом чате проекта. Например: игра на Unity 6, пиши на C#, объясняй коротко";
            theme::notes(ui, "project wishes", 120., &mut project.wishes, hint);
            ui.add_space(6.);
            ui.label("Папка");
            self.project_folder(ui, &mut project);
            ui.add_space(10.);
            ui.horizontal(|ui| {
                let ready = !project.name.trim().is_empty();
                let yes = if new { "Создать" } else { "Сохранить" };
                let yes = ui.add_enabled_ui(ready, |ui| theme::primary(ui, yes)).inner;
                if yes.clicked() || enter && ready {
                    done = Some(true);
                }
                if theme::second(ui, "Отмена").clicked() {
                    done = Some(false);
                }
            });
        });
        // Промах мимо окна не должен стирать написанное.
        let blank = Project { id: project.id.clone(), ..Project::blank() };
        let same = project == blank || hub.desk.projects.contains(&project);
        let missed = modal.backdrop_response.clicked() && !same;
        match done.or((modal.should_close() && !missed).then_some(false)) {
            Some(true) => self.keep_project(hub, project, new),
            Some(false) => (),
            None => self.dialogs.project = Some(project),
        }
    }

    fn project_folder(&mut self, ui: &mut Ui, project: &mut Project) {
        ui.horizontal(|ui| {
            let own = !project.workspace.is_empty();
            let text = if own { crate::text::clip(&project.workspace, 48) } else { "Общая, как в остальных чатах".into() };
            let text = format!("{}  {text}", icon::FOLDER_SIMPLE);
            if theme::second(ui, text).on_hover_text("Выбрать папку, где лежат файлы проекта").clicked() {
                self.pick(Pick::Draft);
            }
            if own && theme::quiet(ui, icon::X, "Вернуть общую папку").clicked() {
                project.workspace.clear();
            }
        });
    }

    fn keep_project(&mut self, hub: &mut Hub, mut project: Project, new: bool) {
        project.name = project.name.trim().to_owned();
        let id = project.id.clone();
        match hub.desk.projects.iter_mut().find(|known| known.id == id) {
            Some(known) => *known = project,
            None => hub.desk.projects.insert(0, project),
        }
        hub.save_projects();
        if new {
            self.new_chat(hub, &id);
        }
    }

    pub(super) fn disband(&mut self, hub: &mut Hub, ctx: &egui::Context) {
        let Some(id) = self.dialogs.disband.clone() else { return };
        let name = hub.desk.projects.iter().find(|p| p.id == id).map_or("", |p| &p.name);
        let about = format!("Указания «{name}» пропадут. Чаты переедут в общий список, папка с файлами останется.");
        let Some(yes) = theme::sure(ctx, "Удалить проект?", &about, "Удалить") else { return };
        self.dialogs.disband = None;
        if !yes {
            return;
        }
        let chats = hub.desk.chats.iter().chain([&hub.desk.current]).filter(|chat| chat.project == id);
        for chat in chats.map(|chat| chat.id.clone()).collect::<Vec<_>>() {
            if hub.desk.current.id == chat && hub.desk.current.messages.is_empty() {
                hub.desk.current.project.clear();
            } else {
                hub.report(|hub| hub.desk.change(&chat, |chat| chat.project.clear()));
            }
        }
        hub.desk.projects.retain(|project| project.id != id);
        hub.save_projects();
    }
}
