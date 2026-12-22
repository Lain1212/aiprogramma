//! Окно приложения: состояние, фоновые задачи и сохранение.
//! Сам разговор с моделью и инструменты живут в `agent`.
mod composer;
mod markdown;
mod models;
mod places;
#[cfg(all(test, feature = "preview"))]
mod preview;
mod settings;
mod sidebar;
mod theme;
mod thread;

use crate::{
    agent::{Agent, Env},
    images,
    monitor::{ResourceMonitor, ResourceSnapshot},
    paths, platform, presence,
    runtime::{Event, Outbox},
    storage::{AppSettings, AppStore, ChatMessage, ChatThread, Role},
    update,
};
use anyhow::Result;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    time::{Duration, Instant},
};

pub fn run() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(presence::TITLE)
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
    Settings,
}

/// Вкладка настроек.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Talk,
    Look,
    Model,
    Skills,
    Program,
}

/// Долгая работа в фоне: загрузка модели, модуля зрения, выбор файла.
struct Job {
    kind: Kind,
    label: String,
    part: Option<f32>,
    stop: Arc<AtomicBool>,
    progress: Receiver<Event>,
    result: Receiver<Result<Option<PathBuf>>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Номер модели в каталоге.
    Model(usize),
    Vision,
    PickModel,
    PickFiles,
    PickFolder,
    PickPictures,
    /// Чат сохраняют в файл.
    Export,
    /// Новая версия приложения.
    Update,
}

/// Пользователь меняет своё прошлое сообщение.
struct Editing {
    index: usize,
    /// Что было в поле ввода до этого.
    draft: String,
}

pub struct App {
    store: AppStore,
    settings: AppSettings,
    saved: AppSettings,
    chats: Vec<ChatThread>,
    /// Открытый чат. Новый попадает в список с первым сообщением.
    current: ChatThread,
    agent: Agent,
    page: Page,
    tab: Tab,
    input: String,
    attached: Vec<String>,
    /// Диски и свободное место, пока открыто меню выбора папки.
    drives: Vec<platform::Drive>,
    /// Сообщение приложения над полем ввода.
    notice: Option<String>,
    job: Option<Job>,
    monitor: ResourceMonitor,
    usage: ResourceSnapshot,
    sampled: Option<Instant>,
    dirty: Option<Instant>,
    memory: String,
    wishes: String,
    /// Файлы моделей в папке приложения.
    found: Vec<PathBuf>,
    pictures: HashMap<String, egui::TextureHandle>,
    heights: HashMap<usize, (f32, f32)>,
    /// Модуль зрения, который можно докачать к выбранной модели.
    missing_vision: Option<&'static crate::download::Asset<'static>>,
    v_down: bool,
    focus: bool,
    editing: Option<Editing>,
    /// Прокрутить переписку к последнему сообщению.
    to_bottom: bool,
    update: update::Check,
    /// Скачанная и проверенная новая версия.
    fresh: Option<PathBuf>,
    confirm_delete: Option<String>,
    /// Чат и его новое название.
    renaming: Option<(String, String)>,
    search: String,
    /// Для какого запроса и какие чаты найдены.
    matches: (String, HashSet<String>),
    hotkey: Option<presence::Hotkey>,
    autostart: bool,
    /// Помощник закончил или ждёт ответа, и пользователю об этом уже сказано.
    told: bool,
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
        let mut monitor = ResourceMonitor::new();
        let usage = monitor.sample();
        let mut app = Self {
            agent: Agent::new(wake),
            page: Page::Chat,
            tab: Tab::default(),
            saved: settings.clone(),
            memory: store.read_memory(),
            wishes: settings.wishes.clone(),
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
            pictures: HashMap::new(),
            heights: HashMap::new(),
            missing_vision: None,
            v_down: false,
            focus: true,
            editing: None,
            to_bottom: false,
            update: update::Check::at_start(ctx),
            fresh: None,
            confirm_delete: None,
            renaming: None,
            search: String::new(),
            matches: Default::default(),
            hotkey: None,
            autostart: presence::autostart(),
            told: true,
        };
        app.refresh_models();
        if !Path::new(&app.settings.model_path).is_file() {
            app.settings.model_path.clear();
            // Модель, уже лежащая в папке, не требует выбора.
            if let [only] = &app.found[..] {
                app.settings.model_path = only.to_string_lossy().into_owned();
            }
        }
        app.model_changed();
        if !cfg!(test) {
            app.listen();
            // Модель загружается, пока человек придумывает вопрос.
            if app.settings.preload && !presence::quiet() {
                app.start_model();
            }
        }
        Ok(app)
    }

    /// Включает или выключает вызов окна клавишами.
    fn listen(&mut self) {
        self.hotkey = None;
        if self.settings.summon {
            self.hotkey = presence::Hotkey::register();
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

    /// Вызывает `f` для чата, над которым работает помощник.
    fn with_agent<T>(
        &mut self,
        f: impl FnOnce(&mut Agent, &mut ChatThread, &Env) -> T,
    ) -> Option<T> {
        let env = Env { settings: &self.settings, store: &self.store };
        let chat = if self.agent.chat_id == self.current.id || self.agent.chat_id.is_empty() {
            &mut self.current
        } else {
            self.chats.iter_mut().find(|c| c.id == self.agent.chat_id)?
        };
        Some(f(&mut self.agent, chat, &env))
    }

    fn halt(&mut self, why: &str) {
        self.unqueue();
        self.with_agent(|a, chat, _| a.stop(chat, why));
        self.dirty.get_or_insert_with(Instant::now);
    }

    fn send(&mut self) {
        let text = self.input.trim().to_owned();
        if text.is_empty() && self.attached.is_empty() {
            return;
        }
        if !self.agent.idle() {
            if self.working_here() && self.editing.is_none() {
                self.input.clear();
                let images = std::mem::take(&mut self.attached);
                self.with_agent(|a, chat, env| a.add(chat, env, &text, images));
                self.heights.clear();
                self.to_bottom = true;
                self.dirty.get_or_insert_with(Instant::now);
            }
            return;
        }
        if self.settings.model_path.is_empty() {
            self.page = Page::Models;
            return;
        }
        let mut message = ChatMessage::new(Role::User, text);
        self.input.clear();
        if let Some(editing) = self.editing.take()
            && let Some(old) = self.current.messages.get_mut(editing.index)
        {
            message.images = std::mem::take(&mut old.images);
            message.added = old.added;
            self.input = editing.draft;
            self.cut(editing.index);
            if editing.index == 0 {
                self.current.title.clear();
            }
        }
        message.images.append(&mut self.attached);
        self.current.push(message);
        self.begin();
    }

    /// Возвращает ждущее сообщение в поле ввода.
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

    /// Заново отвечает на последнее сообщение пользователя.
    fn retry(&mut self) {
        let last = self.current.messages.iter().rposition(|m| m.role == Role::User);
        if let Some(last) = last.filter(|_| self.agent.idle()) {
            self.cut(last + 1);
            self.begin();
        }
    }

    /// Убирает конец переписки вместе с его картинками.
    fn cut(&mut self, len: usize) {
        for message in self.current.messages.split_off(len.min(self.current.messages.len())) {
            for path in message.images.iter().filter_map(|name| self.store.image_path(name)) {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    /// Возвращает своё сообщение в поле ввода. Ответ начнётся с него заново.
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
    }

    /// Возвращает открытый чат в список.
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

    /// Картинки прикрепляются, путь к остальным файлам добавляется в текст.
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

    fn spawn(
        &mut self,
        ctx: &egui::Context,
        kind: Kind,
        work: impl FnOnce(&Outbox, &AtomicBool) -> Result<Option<PathBuf>> + Send + 'static,
    ) {
        if self.job.is_some() {
            self.notice = Some("Сначала закончится то, что уже скачивается или открыто".into());
            return;
        }
        let stop = Arc::<AtomicBool>::default();
        let (flag, wake) = (stop.clone(), ctx.clone());
        let (out, progress) = Outbox::new({
            let ctx = ctx.clone();
            move || ctx.request_repaint()
        });
        let (tx, result) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(work(&out, &flag));
            wake.request_repaint();
        });
        self.job = Some(Job { kind, label: String::new(), part: None, stop, progress, result });
    }

    fn poll_job(&mut self, ctx: &egui::Context) {
        let Some(job) = &mut self.job else { return };
        while let Ok(Event::Progress(label, part)) = job.progress.try_recv() {
            (job.label, job.part) = (label, part);
        }
        let result = match job.result.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err(anyhow::anyhow!("Внутренняя ошибка фоновой задачи")),
        };
        let (kind, stopped) = (job.kind, job.stop.load(Ordering::Acquire));
        self.job = None;
        match (kind, result) {
            (_, Err(_)) if stopped => (),
            (_, Err(e)) => self.notice = Some(format!("{e:#}")),
            (Kind::Model(_) | Kind::PickModel, Ok(Some(path))) => {
                self.refresh_models();
                self.choose_model(&path);
            }
            (Kind::PickFiles, Ok(Some(path))) => self.attach_path(&path),
            (Kind::PickFolder, Ok(Some(path))) => {
                self.settings.workspace = path.to_string_lossy().into_owned()
            }
            (Kind::PickPictures, Ok(Some(path))) => {
                self.settings.keep_pictures_in(path.to_string_lossy().into_owned())
            }
            (Kind::Vision, Ok(_)) => {
                self.model_changed();
                if self.agent.idle() && self.agent.host.running() {
                    self.agent.host.stop();
                    self.start_model();
                }
            }
            (Kind::Export, Ok(Some(path))) => {
                self.notice = Some(format!("Чат сохранён: {}", path.display()))
            }
            (Kind::Update, Ok(Some(path))) => {
                self.fresh = Some(path);
                // Недописанное сообщение и начатую работу перезапуск не прервёт.
                let free = self.input.trim().is_empty() && self.attached.is_empty();
                if self.agent.idle() && free {
                    self.relaunch(ctx);
                }
            }
            (_, Ok(None)) => (),
        }
    }

    /// Скачивает новую версию, потом приложение перезапустится само.
    fn renew(&mut self, ctx: &egui::Context) {
        if self.fresh.is_some() {
            return self.relaunch(ctx);
        }
        if let update::State::Found(release) = self.update.state() {
            self.notice = None;
            self.spawn(ctx, Kind::Update, move |out, stop| {
                update::download(&release, out, stop).map(Some)
            });
        }
    }

    fn relaunch(&mut self, ctx: &egui::Context) {
        let Some(new) = self.fresh.take() else { return };
        self.halt("Приложение обновилось");
        self.save_current();
        self.report(|app| app.store.save_settings(&app.settings));
        self.agent.host.stop();
        match update::apply(&new) {
            Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Err(e) => self.notice = Some(format!("{e:#}")),
        }
    }

    /// Сохраняет переписку в файл Markdown.
    fn export(&mut self, ctx: &egui::Context, id: &str) {
        let chat = std::iter::once(&self.current).chain(&self.chats).find(|c| c.id == id);
        let Some(chat) = chat else { return };
        let text = chat.markdown();
        let name: String =
            chat.title.chars().map(|c| if "\\/:*?\"<>|".contains(c) { ' ' } else { c }).collect();
        self.spawn(ctx, Kind::Export, move |_, _| {
            let file = rfd::FileDialog::new()
                .set_title("Сохранить чат")
                .set_file_name(format!("{}.md", name.trim()))
                .save_file();
            if let Some(path) = &file {
                std::fs::write(path, text)?;
            }
            Ok(file)
        });
    }

    /// Говорит миганием на панели задач, что помощник закончил или ждёт разрешения.
    fn tell(&mut self, ctx: &egui::Context) {
        let waits = self.agent.idle() || matches!(self.agent.state, crate::agent::State::Asking(_));
        if waits && !self.told && self.settings.flash && !ctx.input(|i| i.focused) {
            let kind = egui::UserAttentionType::Informational;
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(kind));
        }
        self.told = waits;
    }

    fn pick(&mut self, ctx: &egui::Context, kind: Kind) {
        self.spawn(ctx, kind, move |_, _| {
            let dialog = rfd::FileDialog::new();
            Ok(match kind {
                Kind::PickModel => dialog
                    .set_title("Выберите модель")
                    .add_filter("Модель GGUF", &["gguf"])
                    .pick_file(),
                Kind::PickFolder => dialog.set_title("Куда сохранять файлы").pick_folder(),
                Kind::PickPictures => dialog.set_title("Куда сохранять картинки").pick_folder(),
                _ => dialog.set_title("Прикрепить файл").pick_file(),
            })
        });
    }

    fn install_vision(&mut self, ctx: &egui::Context) {
        if let Some(asset) = self.missing_vision {
            self.spawn(ctx, Kind::Vision, move |out, stop| {
                crate::projector::install(asset, out, stop).map(Some)
            });
        }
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
        // Дописанное не успело войти в работу: это следующая задача.
        if self.agent.idle() && self.agent.addition.is_some() {
            if self.agent.stopped {
                self.unqueue();
            } else if let Some(message) = self.agent.addition.take() {
                self.with_agent(|_, chat, _| chat.push(message));
                self.with_agent(|a, chat, env| a.begin(chat, env));
                self.heights.clear();
            }
        }
        self.tell(ctx);
        // Масштаб меняется и сочетаниями Ctrl+«плюс» и Ctrl+«минус».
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
        match self.page {
            Page::Chat => self.chat_page(ctx),
            Page::Models => self.models_page(ctx),
            Page::Settings => self.settings_page(ctx),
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
            self.open_chat(ChatThread::blank());
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Comma)) {
            self.open_settings();
        }
        let modal = self.confirm_delete.is_some() || self.renaming.is_some();
        let popup = modal || egui::Popup::is_any_open(ctx);
        if !popup && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            if self.page != Page::Chat {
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
