mod composer;
mod diff;
mod goal;
mod header;
mod lessons;
mod line;
mod markdown;
mod models;
mod phone;
mod picks;
mod places;
mod plans;
mod plugins;
#[cfg(all(test, feature = "preview"))]
mod preview;
mod projects;
mod servers;
mod settings;
mod sidebar;
mod steps;
mod theme;
mod thread;
mod viewer;
mod voice;
mod welcome;

use crate::{
    front::{Front, Opened, Screen, Shape},
    hub::{self, Bell, Hub, Place, Sent, Shared},
    images,
    jobs::Jobs,
    monitor::{ResourceMonitor, ResourceSnapshot},
    platform,
    plugins::own::Recipe,
    presence,
    storage::{AppSettings, Look, Project},
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::Path,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

pub use line::open_line;
use picks::Pick;

const ICON: &[u8] = include_bytes!("../assets/icon.png");
const BRAND: u32 = 48;

/// Показывает окно и возвращается, когда его закрыли.
pub fn open(hub: &Shared, bell: &Bell, front: &Front, small: bool) -> eframe::Result<()> {
    let icon = eframe::icon_data::from_png_bytes(ICON).expect("значок проверяет тест");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(presence::TITLE)
            .with_icon(icon)
            .with_inner_size([1120., 780.])
            .with_min_inner_size([640., 480.]),
        #[cfg(all(test, windows))]
        event_loop_builder: anywhere(),
        ..Default::default()
    };
    eframe::run_native(
        presence::TITLE,
        options,
        Box::new(|cc| {
            let ctx = &cc.egui_ctx;
            let app = App::new(ctx, &hub::lock(hub));
            if small {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
            let opened = front.open(Shape::Window, Shown(ctx.clone()));
            let strip = line::Strip::default();
            Ok(Box::new(Window { app, strip, hub: hub.clone(), bell: bell.clone(), _opened: opened }))
        }),
    )
}

/// Проверки идут не на главном потоке.
#[cfg(all(test, windows))]
fn anywhere() -> Option<eframe::EventLoopBuilderHook> {
    Some(Box::new(|builder| {
        winit::platform::windows::EventLoopBuilderExtWindows::with_any_thread(builder, true);
    }))
}

fn dress(ctx: &egui::Context, settings: &AppSettings) {
    theme::install(ctx);
    theme::apply(ctx, settings.look);
    ctx.set_zoom_factor(settings.zoom as f32 / 100.);
}

/// Просьбы приходят из других потоков, а в это время может рисоваться строка. Поэтому окно названо явно.
struct Shown(egui::Context);

impl Shown {
    fn tell(&self, command: egui::ViewportCommand) {
        self.0.send_viewport_cmd_to(egui::ViewportId::ROOT, command);
    }
}

impl Screen for Shown {
    fn repaint(&self) {
        self.0.request_repaint_of(egui::ViewportId::ROOT);
    }

    fn close(&self) {
        self.tell(egui::ViewportCommand::Close);
    }

    fn flash(&self) {
        if !self.0.input_for(egui::ViewportId::ROOT, |i| i.focused) {
            self.tell(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
        }
    }
}

struct Window {
    app: App,
    strip: line::Strip,
    hub: Shared,
    bell: Bell,
    _opened: Opened,
}

impl eframe::App for Window {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        let mut hub = hub::lock(&self.hub);
        self.app.frame(&mut hub, ctx);
        if hub.line.is_some() {
            let id = egui::ViewportId::from_hash_of("line");
            ctx.show_viewport_immediate(id, line::builder(), |ctx, _| self.strip.show(&mut hub, ctx));
        }
        drop(hub);
        self.bell.nudge();
    }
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
    Links,
    Plans,
    Program,
}

#[derive(Default)]
struct Seen {
    place: (Page, Tab, String),
    since: f64,
}

/// То, что долго готовить заново на каждый кадр.
#[derive(Default)]
struct Cache {
    chat: String,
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
    server: Option<servers::Ask>,
}

impl Dialogs {
    fn open(&self) -> bool {
        self.delete.is_some()
            || self.disband.is_some()
            || self.rename.is_some()
            || self.project.is_some()
            || self.server.is_some()
    }
}

pub struct App {
    page: Page,
    tab: Tab,
    /// Цвета, которые уже применены.
    look: Look,
    drives: Vec<platform::Drive>,
    picks: Jobs<Pick>,
    monitor: ResourceMonitor,
    usage: ResourceSnapshot,
    sampled: Option<Instant>,
    memory: String,
    wishes: String,
    link: String,
    /// Вставленные настройки сервера MCP.
    server: String,
    /// Свой навык, который сейчас правят.
    lesson: Option<(String, Recipe)>,
    /// Адрес своего ретранслятора, пока его пишут.
    relay: String,
    brand: Option<egui::TextureHandle>,
    cache: Cache,
    v_down: bool,
    focus: bool,
    to_bottom: bool,
    dialogs: Dialogs,
    viewer: Option<viewer::Viewer>,
    seen: Seen,
    arrival: thread::Arrival,
    search: Search,
    autostart: bool,
    /// Громкость голоса за последние мгновения.
    levels: VecDeque<f32>,
}

fn brand(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let filter = image::imageops::FilterType::Lanczos3;
    let small = image::load_from_memory(ICON).ok()?.resize_exact(BRAND, BRAND, filter).to_rgba8();
    let pixels = egui::ColorImage::from_rgba_unmultiplied([BRAND as usize; 2], &small);
    Some(ctx.load_texture("brand", pixels, egui::TextureOptions::LINEAR))
}

impl App {
    pub fn new(ctx: &egui::Context, hub: &Hub) -> Self {
        let settings = &hub.desk.settings;
        dress(ctx, settings);
        let mut monitor = ResourceMonitor::new();
        let usage = monitor.sample();
        let wake = ctx.clone();
        Self {
            page: Page::Chat,
            tab: Tab::default(),
            look: settings.look,
            drives: Vec::new(),
            picks: Jobs::new(Arc::new(move || wake.request_repaint())),
            monitor,
            usage,
            sampled: None,
            memory: hub.desk.store.read_memory(),
            wishes: settings.wishes.clone(),
            link: String::new(),
            server: String::new(),
            lesson: None,
            relay: settings.relay.clone(),
            brand: brand(ctx),
            cache: Cache::default(),
            v_down: false,
            focus: true,
            to_bottom: false,
            dialogs: Dialogs::default(),
            viewer: None,
            seen: Seen::default(),
            arrival: Default::default(),
            search: Search::default(),
            autostart: presence::autostart(),
            levels: VecDeque::new(),
        }
    }

    fn choose_model(&mut self, hub: &mut Hub, path: &Path) {
        hub.choose_model(path);
        self.show_chat();
    }

    fn show_chat(&mut self) {
        self.page = Page::Chat;
        self.focus = true;
    }

    fn send(&mut self, hub: &mut Hub) {
        match hub.send() {
            Sent::Added => self.to_bottom = true,
            Sent::NoModel => self.page = Page::Models,
            Sent::Begun | Sent::No => (),
        }
    }

    /// Открывает чат по номеру, если он ещё есть.
    fn visit(&mut self, hub: &mut Hub, id: &str) {
        if hub.desk.chat(id).is_some() {
            hub.show_chat(id);
            self.show_chat();
        }
    }

    fn new_chat(&mut self, hub: &mut Hub, project: &str) {
        hub.new_chat(project);
        self.show_chat();
    }

    /// Windows не сообщает о вставке, если в буфере только картинка: приходит
    /// отпускание V без нажатия.
    fn paste_picture(&mut self, hub: &mut Hub, ctx: &egui::Context) {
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
            hub.attach(bytes);
            self.focus = true;
        }
    }

    fn sample(&mut self, hub: &Hub, ctx: &egui::Context) {
        let every = Duration::from_secs(2);
        if hub.desk.agent.host.running() || self.page != Page::Chat {
            if self.sampled.is_none_or(|t| t.elapsed() >= every) {
                self.usage = self.monitor.sample();
                self.sampled = Some(Instant::now());
            }
            ctx.request_repaint_after(every);
        }
    }

    /// Чат могли сменить и без окна: голосом или из меню у часов.
    fn refresh(&mut self, hub: &mut Hub) {
        if self.cache.chat != hub.desk.current.id {
            self.cache = Cache { chat: hub.desk.current.id.clone(), ..Cache::default() };
        }
        if std::mem::take(&mut hub.desk.reshaped) {
            self.cache.heights.clear();
        }
    }

    pub fn frame(&mut self, hub: &mut Hub, ctx: &egui::Context) {
        self.picked(hub);
        match hub.place.take() {
            Some(Place::Chat) => self.show_chat(),
            Some(Place::Voice) => {
                self.open_settings(hub);
                self.tab = Tab::Voice;
            }
            None => (),
        }
        let zoom = (ctx.zoom_factor() * 100.).round() as u32;
        if zoom != hub.desk.settings.zoom {
            hub.desk.settings.zoom = zoom;
        }
        hub.dragging = ctx.input(|i| i.pointer.any_down());
        if self.look != hub.desk.settings.look && !hub.dragging {
            self.look = hub.desk.settings.look;
            theme::apply(ctx, self.look);
        }
        self.paste_picture(hub, ctx);
        for file in ctx.input(|i| i.raw.dropped_files.clone()) {
            if let Some(path) = file.path {
                hub.attach_path(&path);
                self.focus = true;
            }
        }
        self.sample(hub, ctx);
        self.shortcuts(hub, ctx);
        self.sidebar(hub, ctx);
        self.confirm(hub, ctx);
        self.agree(hub, ctx);
        self.rename(hub, ctx);
        self.disband(hub, ctx);
        self.project_window(hub, ctx);
        self.viewer(hub, ctx);
        self.header(hub, ctx);
        match self.page {
            Page::Chat => self.chat_page(hub, ctx),
            Page::Models => self.models_page(hub, ctx),
            Page::Plugins => self.plugins_page(hub, ctx),
            Page::Settings => self.settings_page(hub, ctx),
        }
        self.cards(hub, ctx);
    }

    /// Новая страница проявляется, а не выскакивает.
    fn appear(&mut self, hub: &Hub, ui: &mut egui::Ui) {
        const TIME: f32 = 0.16;
        let now = ui.input(|i| i.time);
        let place = (self.page, self.tab, hub.desk.current.id.clone());
        if self.seen.place != place {
            self.seen = Seen { place, since: now };
        }
        let part = (now - self.seen.since) as f32 / TIME;
        if part < 1. {
            ui.multiply_opacity(0.2 + 0.8 * part);
            ui.ctx().request_repaint();
        }
    }

    fn open_settings(&mut self, hub: &Hub) {
        self.memory = hub.desk.store.read_memory();
        self.wishes = hub.desk.settings.wishes.clone();
        self.page = Page::Settings;
    }

    fn shortcuts(&mut self, hub: &mut Hub, ctx: &egui::Context) {
        use egui::{Key, Modifiers};
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::N)) {
            self.new_chat(hub, "");
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::K)) {
            hub.desk.settings.sidebar = true;
            self.search.active = true;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::B)) {
            hub.desk.settings.sidebar = !hub.desk.settings.sidebar;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Comma)) {
            self.open_settings(hub);
        }
        let modal = self.dialogs.open() || self.viewer.is_some();
        let popup = modal || egui::Popup::is_any_open(ctx);
        if !popup && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            if hub.talk.busy() {
                hub.talk.quiet();
            } else if self.page != Page::Chat {
                self.page = Page::Chat;
            } else if hub.desk.working_here() {
                hub.halt("Остановлено");
            } else if !self.search.text.is_empty() {
                self.search.text.clear();
            } else {
                hub.cancel_edit();
            }
        }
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
