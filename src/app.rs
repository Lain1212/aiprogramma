mod composer;
mod diff;
mod header;
mod jobs;
mod markdown;
mod models;
mod phone;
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
    desk::Desk,
    computer, images,
    monitor::{ResourceMonitor, ResourceSnapshot},
    paths,
    phone::Phone,
    platform,
    plugins::Plugin,
    presence,
    storage::{AppSettings, ChatMessage, ChatThread, Project, Role},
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
    Phone,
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

/// То, что долго готовить заново на каждый кадр.
#[derive(Default)]
struct Cache {
    pictures: HashMap<String, egui::TextureHandle>,
    diffs: HashMap<String, Rc<crate::diff::Diff>>,
    heights: HashMap<usize, (f32, f32)>,
}

#[derive(Default)]
struct Search {
    active: bool,
    text: String,
    found: (String, HashSet<String>),
}

#[derive(Default)]
struct Dialogs {
    delete: Option<String>,
    disband: Option<String>,
    rename: Option<(String, String)>,
    project: Option<Project>,
}

impl Dialogs {
    fn open(&self) -> bool {
        self.delete.is_some()
            || self.disband.is_some()
            || self.rename.is_some()
            || self.project.is_some()
    }
}

pub struct App {
    desk: Desk,
    saved: AppSettings,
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
    memory: String,
    wishes: String,
    plugins: Vec<Plugin>,
    link: String,
    brand: Option<egui::TextureHandle>,
    cache: Cache,
    v_down: bool,
    focus: bool,
    editing: Option<Editing>,
    to_bottom: bool,
    update: update::Check,
    fresh: Option<PathBuf>,
    dialogs: Dialogs,
    viewer: Option<viewer::Viewer>,
    shown: Shown,
    fresh_from: thread::Arrival,
    search: Search,
    hotkey: Option<presence::Hotkey>,
    autostart: bool,
    told: bool,
    talk: voice::Talk,
    /// Пусто, только если не удалось создать ключ этого компьютера.
    phone: Option<Phone>,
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
        let wake = {
            let ctx = ctx.clone();
            Arc::new(move || ctx.request_repaint())
        };
        let (desk, broken) = Desk::open(data.clone(), wake.clone())?;
        let settings = &desk.settings;
        theme::apply(ctx, settings.look);
        ctx.set_zoom_factor(settings.zoom as f32 / 100.);
        let gentle = settings.gentle;
        let talk = voice::Talk::new(ctx, gentle);
        let name = sysinfo::System::host_name().unwrap_or_else(|| "Компьютер".into());
        let phone = Phone::new(&data, name, talk.ears(), computer::screen, wake).ok();
        let mut monitor = ResourceMonitor::new();
        let usage = monitor.sample();
        let mut app = Self {
            page: Page::Chat,
            tab: Tab::default(),
            saved: settings.clone(),
            memory: desk.store.read_memory(),
            wishes: settings.wishes.clone(),
            desk,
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
            plugins: Vec::new(),
            link: String::new(),
            brand: brand(ctx),
            cache: Cache::default(),
            v_down: false,
            focus: true,
            editing: None,
            to_bottom: false,
            update: update::Check::at_start(ctx),
            fresh: None,
            dialogs: Dialogs::default(),
            viewer: None,
            shown: Shown::default(),
            fresh_from: Default::default(),
            search: Search::default(),
            hotkey: None,
            autostart: presence::autostart(),
            told: true,
            talk,
            phone,
        };
        app.refresh_models();
        app.refresh_plugins();
        if !Path::new(&app.desk.settings.model_path).is_file() {
            app.desk.settings.model_path.clear();
            if let [only] = &app.desk.models[..] {
                app.desk.settings.model_path = only.to_string_lossy().into_owned();
            }
        }
        app.desk.look_for_vision();
        if !cfg!(test) {
            app.listen();
            app.tune_voice(ctx);
            if app.desk.settings.phone {
                app.tune_phone();
            }
            if app.desk.settings.preload && !presence::quiet() {
                app.desk.start_model();
            }
        }
        Ok(app)
    }

    fn listen(&mut self) {
        self.hotkey = None;
        if self.desk.settings.summon {
            self.hotkey = presence::Hotkey::register(presence::Keys::SUMMON, presence::toggle);
            if self.hotkey.is_none() {
                self.desk.settings.summon = false;
                self.notice = Some("Ctrl+Alt+Пробел уже занято другой программой".into());
            }
        }
    }

    fn refresh_models(&mut self) {
        self.desk.models = crate::desk::models::scan(&paths::models());
    }

    fn choose_model(&mut self, path: &Path) {
        if self.desk.settings.model_path != path.to_string_lossy() {
            self.settle();
        }
        self.desk.choose_model(path);
        self.page = Page::Chat;
        self.focus = true;
    }

    /// Замолчать и вернуть в поле ввода то, что ещё не отправлено помощнику.
    fn settle(&mut self) {
        self.talk.quiet();
        self.unqueue();
    }

    fn halt(&mut self, why: &str) {
        self.settle();
        self.desk.stop(why);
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
        let busy = !self.desk.agent.idle();
        if busy && (!self.desk.working_here() || self.editing.is_some()) {
            return false;
        }
        if self.desk.settings.model_path.is_empty() {
            self.page = Page::Models;
            return false;
        }
        let mut message = ChatMessage::new(Role::User, text);
        message.spoken = spoken;
        message.images = std::mem::take(&mut self.attached);
        let id = self.desk.current.id.clone();
        let result = match self.editing.take() {
            Some(editing) => self.desk.rewrite(&id, editing.index, message),
            None => self.desk.send(&id, message),
        };
        self.to_bottom |= busy;
        self.report(|_| result);
        true
    }

    fn unqueue(&mut self) {
        let Some(mut waiting) = self.desk.agent.addition.take() else { return };
        if !self.input.is_empty() && !waiting.content.is_empty() {
            waiting.content.push('\n');
        }
        self.input.insert_str(0, &waiting.content);
        waiting.images.append(&mut self.attached);
        self.attached = waiting.images;
    }

    fn edit(&mut self, index: usize) {
        self.cancel_edit();
        let Some(message) = self.desk.current.messages.get(index) else { return };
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
        self.desk.current = chat;
        self.page = Page::Chat;
        self.focus = true;
        self.cache.heights.clear();
        self.cache.pictures.clear();
        self.cache.diffs.clear();
    }

    fn park(&mut self) {
        let chat = std::mem::replace(&mut self.desk.current, ChatThread::blank());
        if !chat.messages.is_empty() {
            self.report(|app| app.desk.store.save_chat(&chat));
            self.desk.chats.push(chat);
            self.desk.chats.sort_by_key(|c| std::cmp::Reverse(c.updated_at));
        }
    }

    fn report(&mut self, f: impl FnOnce(&mut Self) -> Result<()>) {
        if let Err(e) = f(self) {
            self.notice = Some(format!("{e:#}"));
        }
    }

    fn attach(&mut self, bytes: Result<Vec<u8>>) {
        self.report(|app| {
            anyhow::ensure!(app.attached.len() < 6, "Не больше шести картинок в сообщении");
            let name = app.desk.store.save_image(&images::shrink(&bytes?)?)?;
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
        let waits = self.desk.agent.idle() || matches!(self.desk.agent.state, crate::agent::State::Asking(_));
        if waits && !self.told && self.desk.settings.flash && !ctx.input(|i| i.focused) {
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
        if self.desk.agent.host.running() || self.page != Page::Chat {
            if self.sampled.is_none_or(|t| t.elapsed() >= every) {
                self.usage = self.monitor.sample();
                self.sampled = Some(Instant::now());
            }
            ctx.request_repaint_after(every);
        }
    }

    pub fn frame(&mut self, ctx: &egui::Context) {
        self.poll_job(ctx);
        self.serve_phone(ctx);
        let result = self.desk.tick();
        self.report(|_| result);
        if self.desk.agent.idle() && self.desk.agent.addition.is_some() {
            self.unqueue();
        }
        if std::mem::take(&mut self.desk.reshaped) {
            self.cache.heights.clear();
        }
        self.converse();
        self.tell(ctx);
        let zoom = (ctx.zoom_factor() * 100.).round() as u32;
        if zoom != self.desk.settings.zoom {
            self.desk.settings.zoom = zoom;
        }
        if self.desk.settings != self.saved && !ctx.input(|i| i.pointer.any_down()) {
            if self.desk.settings.look != self.saved.look {
                theme::apply(ctx, self.desk.settings.look);
            }
            if self.desk.settings.summon != self.saved.summon {
                self.listen();
            }
            if self.desk.settings.phone != self.saved.phone {
                self.tune_phone();
            }
            if self.desk.settings.voice != self.saved.voice {
                self.tune_voice(ctx);
            }
            self.desk.store.keep_pictures_in(&self.desk.settings.pictures);
            self.saved = self.desk.settings.clone();
            self.report(|app| app.desk.store.save_settings(&app.desk.settings));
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
        self.show_phone(ctx);
    }

    /// Новая страница проявляется, а не выскакивает.
    fn appear(&mut self, ui: &mut egui::Ui) {
        const TIME: f32 = 0.16;
        let now = ui.input(|i| i.time);
        let place = (self.page, self.tab, self.desk.current.id.clone());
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
        self.memory = self.desk.store.read_memory();
        self.wishes = self.desk.settings.wishes.clone();
        self.page = Page::Settings;
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers};
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::N)) {
            self.new_chat("");
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::K)) {
            self.desk.settings.sidebar = true;
            self.search.active = true;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::B)) {
            self.desk.settings.sidebar = !self.desk.settings.sidebar;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Comma)) {
            self.open_settings();
        }
        let modal = self.dialogs.open() || self.viewer.is_some();
        let popup = modal || egui::Popup::is_any_open(ctx);
        if !popup && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            if self.talk.busy() {
                self.talk.quiet();
            } else if self.page != Page::Chat {
                self.page = Page::Chat;
            } else if self.desk.working_here() {
                self.halt("Остановлено");
            } else if !self.search.text.is_empty() {
                self.search.text.clear();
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
        let _ = self.desk.save();
        self.desk.agent.host.stop();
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
