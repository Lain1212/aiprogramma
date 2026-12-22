mod composer;
mod diff;
mod header;
mod jobs;
mod markdown;
mod models;
mod places;
mod plugins;
#[cfg(all(test, feature = "preview"))]
mod preview;
mod projects;
mod settings;
mod sidebar;
mod steps;
mod theme;
mod thread;
mod viewer;
mod voice;
mod welcome;

use crate::{
    agent::{Agent, Env},
    images,
    monitor::{ResourceMonitor, ResourceSnapshot},
    paths, platform,
    plugins::{Plugin, Skill},
    presence,
    storage::{AppSettings, AppStore, ChatMessage, ChatThread, Project, Role},
    update,
};
use anyhow::Result;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use jobs::{Job, Kind};

const ICON: &[u8] = include_bytes!("../assets/icon.png");
const BRAND: u32 = 48;

pub fn run() -> eframe::Result<()> {
    let icon = eframe::icon_data::from_png_bytes(ICON).expect("значок проверяет тест");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(presence::TITLE)
            .with_icon(icon)
            .with_inner_size([1120., 780.])
            .with_min_inner_size([640., 480.]),
        ..Default::default()
    };
    eframe::run_native(
        presence::TITLE,
        options,
        Box::new(|cc| {
            let data = paths::data();
            let moved = paths::migrate(&data);
            let mut app = App::new(&cc.egui_ctx, data)?;
            if presence::quiet() {
                cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
            match moved {
                Ok(Some(from)) => {
                    app.notice = Some(format!("Чаты и память перенесены из {}", from.display()))
                }
                Err(e) => app.notice = Some(format!("Старые чаты не перенеслись: {e:#}")),
                Ok(None) => (),
            }
            Ok(Box::new(app))
        }),
    )
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Page {
    #[default]
    Chat,
    Models,
    Plugins,
    Settings,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Talk,
    Look,
    Model,
    Skills,
    Voice,
    Program,
}

struct Editing {
    index: usize,
    draft: String,
}

#[derive(Default)]
struct Shown {
    place: (Page, Tab, String),
    since: f64,
}

pub struct App {
    store: AppStore,
    settings: AppSettings,
    saved: AppSettings,
    chats: Vec<ChatThread>,
    projects: Vec<Project>,
    current: ChatThread,
    agent: Agent,
    page: Page,
    tab: Tab,
    input: String,
    attached: Vec<String>,
    drives: Vec<platform::Drive>,
    notice: Option<String>,
    job: Option<Job>,
    monitor: ResourceMonitor,
    usage: ResourceSnapshot,
    sampled: Option<Instant>,
    dirty: Option<Instant>,
    memory: String,
    wishes: String,
    found: Vec<PathBuf>,
    plugins: Vec<Plugin>,
    skills: Vec<Skill>,
    link: String,
    brand: Option<egui::TextureHandle>,
    pictures: HashMap<String, egui::TextureHandle>,
    diffs: HashMap<String, Rc<crate::diff::Diff>>,
    heights: HashMap<usize, (f32, f32)>,
    missing_vision: Option<&'static crate::download::Asset<'static>>,
    v_down: bool,
    focus: bool,
    editing: Option<Editing>,
    to_bottom: bool,
    update: update::Check,
    fresh: Option<PathBuf>,
    confirm_delete: Option<String>,
    confirm_disband: Option<String>,
    renaming: Option<(String, String)>,
    drafting: Option<Project>,
    viewer: Option<viewer::Viewer>,
    shown: Shown,
    fresh_from: thread::Arrival,
    searching: bool,
    search: String,
    matches: (String, HashSet<String>),
    hotkey: Option<presence::Hotkey>,
    autostart: bool,
    told: bool,
    talk: voice::Talk,
}

fn brand(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let filter = image::imageops::FilterType::Lanczos3;
    let small = image::load_from_memory(ICON).ok()?.resize_exact(BRAND, BRAND, filter).to_rgba8();
    let pixels = egui::ColorImage::from_rgba_unmultiplied([BRAND as usize; 2], &small);
    Some(ctx.load_texture("brand", pixels, egui::TextureOptions::LINEAR))
}

impl App {
    pub fn new(ctx: &egui::Context, data: PathBuf) -> Result<Self> {
        theme::install(ctx);
        let mut store = AppStore::open(data)?;
        let settings = store.load_settings();
        store.keep_pictures_in(&settings.pictures);
        theme::apply(ctx, settings.look);
        ctx.set_zoom_factor(settings.zoom as f32 / 100.);
        let (chats, broken) = store.load_chats();
        let wake = {
            let ctx = ctx.clone();
            Arc::new(move || ctx.request_repaint())
        };
        let gentle = settings.gentle;
        let mut monitor = ResourceMonitor::new();
        let usage = monitor.sample();
        let mut app = Self {
            agent: Agent::new(wake),
            page: Page::Chat,
            tab: Tab::default(),
            saved: settings.clone(),
            memory: store.read_memory(),
            wishes: settings.wishes.clone(),
            projects: store.load_projects(),
            store,
            settings,
            chats,
            current: ChatThread::blank(),
            input: String::new(),
            attached: Vec::new(),
            drives: Vec::new(),
            notice: (broken > 0).then(|| {
                format!("Не прочитано чатов: {broken}. Файлы сохранены рядом с пометкой .broken")
            }),
            job: None,
            monitor,
            usage,
            sampled: None,
            dirty: None,
            found: Vec::new(),
            plugins: Vec::new(),
            skills: Vec::new(),
            link: String::new(),
            brand: brand(ctx),
            pictures: HashMap::new(),
            diffs: HashMap::new(),
            heights: HashMap::new(),
            missing_vision: None,
            v_down: false,
            focus: true,
            editing: None,
            to_bottom: false,
            update: update::Check::at_start(ctx),
            fresh: None,
            confirm_delete: None,
            confirm_disband: None,
            renaming: None,
            drafting: None,
            viewer: None,
            shown: Shown::default(),
            fresh_from: Default::default(),
            searching: false,
            search: String::new(),
            matches: Default::default(),
            hotkey: None,
            autostart: presence::autostart(),
            told: true,
            talk: voice::Talk::new(ctx, gentle),
        };
        app.refresh_models();
        app.refresh_plugins();
        if !Path::new(&app.settings.model_path).is_file() {
            app.settings.model_path.clear();
            if let [only] = &app.found[..] {
                app.settings.model_path = only.to_string_lossy().into_owned();
            }
        }
        app.model_changed();
        if !cfg!(test) {
            app.listen();
            app.tune_voice(ctx);
            if app.settings.preload && !presence::quiet() {
                app.start_model();
            }
        }
        Ok(app)
    }

    fn listen(&mut self) {
        self.hotkey = None;
        if self.settings.summon {
            self.hotkey = presence::Hotkey::register(presence::Keys::SUMMON, presence::toggle);
            if self.hotkey.is_none() {
                self.settings.summon = false;
                self.notice = Some("Ctrl+Alt+Пробел уже занято другой программой".into());
            }
        }
    }

    fn refresh_models(&mut self) {
        self.found = models::scan(&paths::models());
    }

    fn model_changed(&mut self) {
        let model = Path::new(&self.settings.model_path);
        self.missing_vision = (model.is_file()
            && crate::projector::choose(model, &self.settings.mmproj).is_none())
        .then(|| crate::projector::downloadable(model))
        .flatten();
    }

    fn choose_model(&mut self, path: &Path) {
        let path = path.to_string_lossy().into_owned();
        if self.settings.model_path != path {
            self.halt("Модель сменили");
            self.agent.host.stop();
            self.settings.model_path = path;
            self.settings.mmproj.clear();
            self.model_changed();
        }
        self.page = Page::Chat;
        self.focus = true;
        self.start_model();
    }

    fn start_model(&mut self) {
        if !self.agent.host.running() && !self.settings.model_path.is_empty() {
            self.agent.host.start(crate::agent::config(&self.settings));
        }
    }

    fn working_here(&self) -> bool {
        !self.agent.idle() && self.agent.chat_id == self.current.id
    }

    fn with_agent<T>(
        &mut self,
        f: impl FnOnce(&mut Agent, &mut ChatThread, &Env) -> T,
    ) -> Option<T> {
        let chat = if self.agent.chat_id == self.current.id || self.agent.chat_id.is_empty() {
            &mut self.current
        } else {
            self.chats.iter_mut().find(|c| c.id == self.agent.chat_id)?
        };
        let env = Env {
            settings: &self.settings,
            store: &self.store,
            skills: &self.skills,
            project: self.projects.iter().find(|project| project.id == chat.project),
        };
        Some(f(&mut self.agent, chat, &env))
    }

    fn halt(&mut self, why: &str) {
        self.talk.quiet();
        self.unqueue();
        self.with_agent(|a, chat, _| a.stop(chat, why));
        self.dirty.get_or_insert_with(Instant::now);
    }

    fn send(&mut self) {
        let text = self.input.trim().to_owned();
        let draft = self.editing.as_ref().map(|e| e.draft.clone()).unwrap_or_default();
        if self.submit(text, false) {
            self.input = draft;
            self.talk.quiet();
        }
    }

    fn submit(&mut self, text: String, spoken: bool) -> bool {
        if text.is_empty() && self.attached.is_empty() {
            return false;
        }
        if !self.agent.idle() {
            if !self.working_here() || self.editing.is_some() {
                return false;
            }
            let images = std::mem::take(&mut self.attached);
            self.with_agent(|a, chat, env| a.add(chat, env, &text, images));
            self.heights.clear();
            self.to_bottom = true;
            self.dirty.get_or_insert_with(Instant::now);
            return true;
        }
        if self.settings.model_path.is_empty() {
            self.page = Page::Models;
            return false;
        }
        let mut message = ChatMessage::new(Role::User, text);
        message.spoken = spoken;
        if let Some(editing) = self.editing.take()
            && let Some(old) = self.current.messages.get_mut(editing.index)
        {
            message.images = std::mem::take(&mut old.images);
            message.added = old.added;
            self.cut(editing.index);
            if editing.index == 0 {
                self.current.title.clear();
            }
        }
        message.images.append(&mut self.attached);
        self.current.push(message);
        self.begin();
        true
    }

    fn unqueue(&mut self) {
        let Some(mut waiting) = self.agent.addition.take() else { return };
        if !self.input.is_empty() && !waiting.content.is_empty() {
            waiting.content.push('\n');
        }
        self.input.insert_str(0, &waiting.content);
        waiting.images.append(&mut self.attached);
        self.attached = waiting.images;
    }

    fn begin(&mut self) {
        self.heights.clear();
        self.agent.chat_id = self.current.id.clone();
        self.with_agent(|a, chat, env| a.begin(chat, env));
        self.save_current();
    }

    fn retry(&mut self) {
        let last = self.current.messages.iter().rposition(|m| m.role == Role::User);
        if let Some(last) = last.filter(|_| self.agent.idle()) {
            self.cut(last + 1);
            self.begin();
        }
    }

    fn cut(&mut self, len: usize) {
        for message in self.current.messages.split_off(len.min(self.current.messages.len())) {
            for path in message.images.iter().filter_map(|name| self.store.image_path(name)) {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    fn edit(&mut self, index: usize) {
        self.cancel_edit();
        let Some(message) = self.current.messages.get(index) else { return };
        let draft = std::mem::replace(&mut self.input, message.content.clone());
        self.editing = Some(Editing { index, draft });
        self.focus = true;
    }

    fn cancel_edit(&mut self) {
        if let Some(editing) = self.editing.take() {
            self.input = editing.draft;
        }
    }

    fn open_chat(&mut self, chat: ChatThread) {
        self.cancel_edit();
        self.park();
        self.current = chat;
        self.page = Page::Chat;
        self.focus = true;
        self.heights.clear();
        self.pictures.clear();
        self.diffs.clear();
    }

    fn park(&mut self) {
        let chat = std::mem::replace(&mut self.current, ChatThread::blank());
        if !chat.messages.is_empty() {
            self.report(|app| app.store.save_chat(&chat));
            self.chats.push(chat);
            self.chats.sort_by_key(|c| std::cmp::Reverse(c.updated_at));
        }
    }

    fn save_current(&mut self) {
        self.dirty = None;
        let id = self.agent.chat_id.clone();
        let result = [&self.current]
            .into_iter()
            .chain(self.chats.iter().filter(|c| c.id == id))
            .filter(|c| !c.messages.is_empty())
            .try_for_each(|c| self.store.save_chat(c));
        self.report(|_| result);
    }

    fn report(&mut self, f: impl FnOnce(&mut Self) -> Result<()>) {
        if let Err(e) = f(self) {
            self.notice = Some(format!("{e:#}"));
        }
    }

    fn attach(&mut self, bytes: Result<Vec<u8>>) {
        self.report(|app| {
            anyhow::ensure!(app.attached.len() < 6, "Не больше шести картинок в сообщении");
            let name = app.store.save_image(&images::shrink(&bytes?)?)?;
            app.attached.push(name);
            Ok(())
        });
        self.focus = true;
    }

    fn attach_path(&mut self, path: &Path) {
        let picture = path.extension().is_some_and(|x| {
            ["png", "jpg", "jpeg"].iter().any(|e| x.eq_ignore_ascii_case(e))
        });
        if picture {
            self.attach(std::fs::read(path).map_err(Into::into));
        } else {
            if !self.input.is_empty() && !self.input.ends_with(char::is_whitespace) {
                self.input.push(' ');
            }
            self.input.push_str(&format!("\"{}\" ", path.display()));
        }
    }

    fn tell(&mut self, ctx: &egui::Context) {
        let waits = self.agent.idle() || matches!(self.agent.state, crate::agent::State::Asking(_));
        if waits && !self.told && self.settings.flash && !ctx.input(|i| i.focused) {
            let kind = egui::UserAttentionType::Informational;
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(kind));
        }
        self.told = waits;
    }

    /// Windows не сообщает о вставке, если в буфере только картинка: приходит
    /// отпускание V без нажатия.
    fn paste_picture(&mut self, ctx: &egui::Context) {
        let mut paste = false;
        ctx.input(|i| {
            for event in &i.events {
                match event {
                    egui::Event::Paste(_) => self.v_down = true,
                    egui::Event::Key { key: egui::Key::V, pressed: true, .. } => self.v_down = true,
                    egui::Event::Key { key: egui::Key::V, pressed: false, .. } => {
                        paste |= !std::mem::take(&mut self.v_down);
                    }
                    _ => (),
                }
            }
        });
        if paste
            && self.page == Page::Chat
            && let Ok(picture) = arboard::Clipboard::new().and_then(|mut c| c.get_image())
        {
            let bytes =
                images::from_rgba(picture.width, picture.height, picture.bytes.into_owned());
            self.attach(bytes);
        }
    }

    fn sample(&mut self, ctx: &egui::Context) {
        let every = Duration::from_secs(2);
        if self.agent.host.running() || self.page != Page::Chat {
            if self.sampled.is_none_or(|t| t.elapsed() >= every) {
                self.usage = self.monitor.sample();
                self.sampled = Some(Instant::now());
            }
            ctx.request_repaint_after(every);
        }
    }

    pub fn frame(&mut self, ctx: &egui::Context) {
        self.poll_job(ctx);
        if self.with_agent(|a, chat, env| a.tick(chat, env)) == Some(true) {
            self.dirty.get_or_insert_with(Instant::now);
        }
        if self.agent.idle() && self.agent.addition.is_some() {
            if self.agent.stopped {
                self.unqueue();
            } else if let Some(message) = self.agent.addition.take() {
                self.with_agent(|_, chat, _| chat.push(message));
                self.with_agent(|a, chat, env| a.begin(chat, env));
                self.heights.clear();
            }
        }
        self.converse();
        self.tell(ctx);
        let zoom = (ctx.zoom_factor() * 100.).round() as u32;
        if zoom != self.settings.zoom {
            self.settings.zoom = zoom;
        }
        let late = self.dirty.is_some_and(|t| t.elapsed() > Duration::from_secs(3));
        if late || self.dirty.is_some() && self.agent.idle() {
            self.save_current();
        }
        if self.settings != self.saved && !ctx.input(|i| i.pointer.any_down()) {
            if self.settings.look != self.saved.look {
                theme::apply(ctx, self.settings.look);
            }
            if self.settings.summon != self.saved.summon {
                self.listen();
            }
            if self.settings.voice != self.saved.voice {
                self.tune_voice(ctx);
            }
            self.store.keep_pictures_in(&self.settings.pictures);
            self.saved = self.settings.clone();
            self.report(|app| app.store.save_settings(&app.settings));
        }
        self.paste_picture(ctx);
        for file in ctx.input(|i| i.raw.dropped_files.clone()) {
            if let Some(path) = file.path {
                self.attach_path(&path);
            }
        }
        self.sample(ctx);
        self.shortcuts(ctx);
        self.sidebar(ctx);
        self.confirm(ctx);
        self.rename(ctx);
        self.disband(ctx);
        self.project_window(ctx);
        self.viewer(ctx);
        self.header(ctx);
        match self.page {
            Page::Chat => self.chat_page(ctx),
            Page::Models => self.models_page(ctx),
            Page::Plugins => self.plugins_page(ctx),
            Page::Settings => self.settings_page(ctx),
        }
    }

    /// Новая страница проявляется, а не выскакивает.
    fn appear(&mut self, ui: &mut egui::Ui) {
        const TIME: f32 = 0.16;
        let now = ui.input(|i| i.time);
        let place = (self.page, self.tab, self.current.id.clone());
        if self.shown.place != place {
            self.shown = Shown { place, since: now };
        }
        let part = (now - self.shown.since) as f32 / TIME;
        if part < 1. {
            ui.multiply_opacity(0.2 + 0.8 * part);
            ui.ctx().request_repaint();
        }
    }

    fn open_settings(&mut self) {
        self.memory = self.store.read_memory();
        self.wishes = self.settings.wishes.clone();
        self.page = Page::Settings;
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers};
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::N)) {
            self.new_chat("");
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::K)) {
            self.settings.sidebar = true;
            self.searching = true;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::B)) {
            self.settings.sidebar = !self.settings.sidebar;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Comma)) {
            self.open_settings();
        }
        let modal = self.confirm_delete.is_some()
            || self.confirm_disband.is_some()
            || self.renaming.is_some()
            || self.drafting.is_some()
            || self.viewer.is_some();
        let popup = modal || egui::Popup::is_any_open(ctx);
        if !popup && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            if self.talk.busy() {
                self.talk.quiet();
            } else if self.page != Page::Chat {
                self.page = Page::Chat;
            } else if self.working_here() {
                self.halt("Остановлено");
            } else if !self.search.is_empty() {
                self.search.clear();
            } else {
                self.cancel_edit();
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.frame(ctx);
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.halt("Приложение закрыли");
        self.save_current();
        self.agent.host.stop();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_icon_is_readable() {
        let icon = eframe::icon_data::from_png_bytes(super::ICON).unwrap();
        assert_eq!((icon.width, icon.height), (256, 256));
    }
}
