use crate::{
    memory,
    monitor::{ResourceMonitor, ResourceSnapshot},
    runtime::{self, ApiMessage, RuntimeEvent},
    storage::{AppSettings, AppStore, ChatMessage, ChatThread, Role, APP_ROOT},
};

use eframe::egui::{self, Align, Color32, Layout, RichText, ScrollArea, TextEdit};
use std::{
    path::Path,
    process::Child,
    sync::{atomic::{AtomicBool, Ordering}, mpsc},

    time::{Duration, Instant},
};

const BG: Color32 = Color32::from_rgb(19, 21, 25);
const PANEL: Color32 = Color32::from_rgb(27, 30, 35);
const CARD: Color32 = Color32::from_rgb(35, 39, 45);
const ACCENT: Color32 = Color32::from_rgb(86, 145, 234);
const GREEN: Color32 = Color32::from_rgb(93, 190, 133);
const MUTED: Color32 = Color32::from_rgb(157, 165, 176);

pub struct LocalPcAgent {
    store: AppStore,
    settings: AppSettings,
    chats: Vec<ChatThread>,
    active_chat_id: String,
    input: String,
    memory_text: String,
    show_memory: bool,
    show_settings: bool,
    need_engine: bool,
    installing: bool,
    start_after_install: bool,
    runtime_child: Option<Child>,
    runtime_ready: bool,
    runtime_starting: bool,
    generating: bool,
    cancel_generation: std::sync::Arc<AtomicBool>,
    event_tx: mpsc::Sender<RuntimeEvent>,
    event_rx: mpsc::Receiver<RuntimeEvent>,
    status: String,
    error: Option<String>,
    monitor: ResourceMonitor,
    resources: ResourceSnapshot,
    last_sample: Instant,
    last_activity: Instant,
}

impl LocalPcAgent {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let mut style = (*cc.egui_ctx.style()).clone();
        style.spacing.item_spacing = egui::vec2(10.0, 9.0);
        style.visuals.window_fill = BG;
        style.visuals.panel_fill = BG;
        cc.egui_ctx.set_style(style);

        let store = AppStore::new().expect("Не удалось создать локальные данные приложения");
        let settings = store.load_settings();
        let mut chats = store.load_chats();
        if chats.is_empty() { chats.push(ChatThread::blank()); }
        let active_chat_id = chats[0].id.clone();
        let memory_text = store.read_memory();
        let (event_tx, event_rx) = mpsc::channel();
        let mut settings = settings;
        Self::locate_engine(&mut settings);
        let _ = store.save_settings(&settings);

        Self {
            store, settings, chats, active_chat_id, input: String::new(), memory_text,
            show_memory: false, show_settings: false, need_engine: false,
            installing: false, start_after_install: false, runtime_child: None,
            runtime_ready: false, runtime_starting: false, generating: false,
            cancel_generation: std::sync::Arc::new(AtomicBool::new(false)),
            event_tx, event_rx, status: "Модель выключена".into(), error: None,
            monitor: ResourceMonitor::new(), resources: ResourceSnapshot::default(),
            last_sample: Instant::now() - Duration::from_secs(5),
            last_activity: Instant::now(),
        }
    }

    fn active_chat(&self) -> Option<&ChatThread> {
        self.chats.iter().find(|chat| chat.id == self.active_chat_id)
    }

    fn active_chat_mut(&mut self) -> Option<&mut ChatThread> {
        self.chats.iter_mut().find(|chat| chat.id == self.active_chat_id)
    }

    fn save_active_chat(&self) {
        if let Some(chat) = self.active_chat() { let _ = self.store.save_chat(chat); }
    }

    fn add_message(&mut self, role: Role, text: impl Into<String>) {
        if let Some(chat) = self.active_chat_mut() { chat.add_message(ChatMessage::new(role, text)); }
        self.save_active_chat();
    }

    fn create_chat(&mut self) {
        let chat = ChatThread::blank();
        self.active_chat_id = chat.id.clone();
        self.chats.insert(0, chat);
        self.save_active_chat();
    }

    fn select_model(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Выбери GGUF-модель (для split-модели выбери shard 00001)")
            .add_filter("GGUF", &["gguf"])
            .pick_file()
        {
            self.settings.model_path = path.to_string_lossy().to_string();
            let _ = self.store.save_settings(&self.settings);
        }
    }

    fn locate_engine(settings: &mut AppSettings) -> bool {
        let roots = [runtime::runtime_root(), Path::new(APP_ROOT).join("Runtime")];
        if let Some(path) = runtime::resolve_server(&settings.llama_server_path, &roots) {
            settings.llama_server_path = path;
            return true;
        }
        false
    }

    fn select_engine(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Выбери llama-server.exe")
            .add_filter("llama-server", &["exe"])
            .pick_file()
        {
            self.settings.llama_server_path = path.to_string_lossy().to_string();
            let _ = self.store.save_settings(&self.settings);
        }
    }

    fn install_engine(&mut self, cuda: bool) {
        if self.installing || self.runtime_child.is_some() { return; }
        self.installing = true;
        self.start_after_install = self.need_engine;
        self.need_engine = false;
        self.status = "Готовлю загрузку llama.cpp…".into();
        self.error = None;
        runtime::download_engine(self.event_tx.clone(), runtime::runtime_root(), cuda);
    }

    fn engine_buttons(&mut self, ui: &mut egui::Ui) {
        ui.label(format!("Скачать llama.cpp {} с GitHub в {}", runtime::ENGINE_VERSION, runtime::runtime_root().display()));
        ui.horizontal(|ui| {
            if ui.button("CPU (28 МБ)").clicked() { self.install_engine(false); }
            if ui.button("NVIDIA CUDA 12.4 (782 МБ)").clicked() { self.install_engine(true); }
        });
    }

    fn draw_engine_window(&mut self, ctx: &egui::Context) {
        if !self.need_engine { return; }
        egui::Window::new("Для запуска нужен llama.cpp").collapsible(false).resizable(false).show(ctx, |ui| {
            ui.label("Выбери готовый движок или скачай его. Затем модель запустится автоматически.");
            if ui.button("Выбрать llama-server.exe…").clicked() {
                self.select_engine();
                if Path::new(&self.settings.llama_server_path).is_file() {
                    self.need_engine = false;
                    self.start_model();
                }
            }
            self.engine_buttons(ui);
            if ui.button("Отмена").clicked() { self.need_engine = false; }
        });
    }

    fn start_model(&mut self) {
        if self.installing || self.runtime_child.is_some() || self.runtime_starting { return; }
        if let Err(error) = runtime::validate_model_path(&self.settings.model_path) {
            self.error = Some(error.to_string());
            return;
        }
        if !Self::locate_engine(&mut self.settings) {
            self.error = None;
            self.need_engine = true;
            return;
        }
        self.need_engine = false;
        let _ = self.store.save_settings(&self.settings);
        match runtime::spawn_server(
            &self.settings.llama_server_path,
            &self.settings.model_path,
            self.settings.context_size,
            self.settings.gpu_layers,
        ) {
            Ok(child) => {
                self.runtime_child = Some(child);
                self.runtime_ready = false;
                self.runtime_starting = true;
                self.generating = false;
                self.status = "Загружаю модель в память…".into();
                self.error = None;
                self.last_activity = Instant::now();
                runtime::wait_for_server(self.event_tx.clone());
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    fn stop_model(&mut self, reason: &str) {
        self.cancel_generation.store(true, Ordering::Relaxed);
        runtime::stop_server(&mut self.runtime_child);
        self.runtime_ready = false;
        self.runtime_starting = false;
        self.generating = false;
        self.status = reason.to_owned();
        self.last_activity = Instant::now();
    }

    fn send_message(&mut self) {
        let prompt = self.input.trim().to_owned();
        if prompt.is_empty() || self.generating { return; }
        self.input.clear();

        if let Some(note) = prompt.strip_prefix("Запомни:").or_else(|| prompt.strip_prefix("/remember ")) {
            match self.store.append_memory_note(note) {
                Ok(()) => {
                    self.memory_text = self.store.read_memory();
                    self.add_message(Role::User, prompt);
                    self.add_message(Role::Assistant, "Записал это в локальную память на этом компьютере. Между чатами она будет доступна модели.");
                }
                Err(error) => self.error = Some(format!("Не удалось записать память: {error}")),
            }
            return;
        }

        if !self.runtime_ready {
            self.error = Some("Сначала нажми «Включить модель». Пока она выключена, запросы не отправляются.".into());
            self.input = prompt;
            return;
        }

        self.add_message(Role::User, prompt);
        self.add_message(Role::Assistant, "");
        self.generating = true;
        self.error = None;
        self.status = "Модель отвечает…".into();
        self.last_activity = Instant::now();
        self.cancel_generation.store(false, Ordering::Relaxed);

        let Some(chat) = self.active_chat() else { return; };
        let mut api_messages = Vec::new();
        api_messages.push(ApiMessage { role: "system".to_owned(), content: memory::system_prompt(&self.memory_text) });
        let recent = chat.messages.iter().rev().take(20).collect::<Vec<_>>();
        for message in recent.into_iter().rev() {
            api_messages.push(ApiMessage { role: message.role.as_api_role().to_owned(), content: message.content.clone() });
        }
        runtime::stream_chat(api_messages, 1024, self.event_tx.clone(), self.cancel_generation.clone());
    }

    fn handle_runtime_events(&mut self) {
        while let Ok(event) = self.event_rx.try_recv() {
            match event {
                RuntimeEvent::Ready(Ok(())) => {
                    self.runtime_ready = true;
                    self.runtime_starting = false;
                    self.status = "Модель включена".into();
                    self.error = None;
                    self.last_activity = Instant::now();
                }
                RuntimeEvent::Ready(Err(error)) => {
                    self.runtime_starting = false;
                    self.status = "Не удалось загрузить модель".into();
                    self.error = Some(error);
                    runtime::stop_server(&mut self.runtime_child);
                }
                RuntimeEvent::Token(token) => {
                    if let Some(chat) = self.active_chat_mut() {
                        if let Some(message) = chat.messages.last_mut() {
                            if matches!(&message.role, Role::Assistant) { message.content.push_str(&token); }
                        }
                    }
                    self.save_active_chat();
                }
                RuntimeEvent::Complete(result) => {
                    self.generating = false;
                    self.last_activity = Instant::now();
                    if let Err(error) = result {
                        if !self.cancel_generation.load(Ordering::Relaxed) {
                            if let Some(chat) = self.active_chat_mut() {
                                if let Some(message) = chat.messages.last_mut() {
                                    if message.content.is_empty() { message.content = format!("Не получилось получить ответ: {error}"); }
                                    else { message.content.push_str(&format!("\n\n[Ошибка: {error}]")); }
                                }
                            }
                            self.error = Some(error);
                        }
                    }
                    if self.runtime_ready { self.status = "Модель включена".into(); }
                    self.save_active_chat();
                }
                RuntimeEvent::EngineInstalled(Ok(path)) => {
                    self.installing = false;
                    self.settings.llama_server_path = path;
                    let _ = self.store.save_settings(&self.settings);
                    self.status = "Движок llama.cpp готов. Модель ещё выключена.".into();
                    self.error = None;
                    if std::mem::take(&mut self.start_after_install) { self.start_model(); }
                }
                RuntimeEvent::EngineInstalled(Err(error)) => {
                    self.installing = false;
                    self.start_after_install = false;
                    self.status = "Не удалось скачать движок".into();
                    self.error = Some(error);
                }
                RuntimeEvent::Status(text) => self.status = text,
            }
        }
    }

    fn refresh_runtime_state(&mut self) {
        if self.last_sample.elapsed() >= Duration::from_secs(1) {
            let pid = self.runtime_child.as_ref().map(Child::id);
            self.resources = self.monitor.sample(pid);
            self.last_sample = Instant::now();
        }
        if let Some(child) = self.runtime_child.as_mut() {
            if let Ok(Some(exit)) = child.try_wait() {
                self.runtime_child = None;
                self.runtime_ready = false;
                self.runtime_starting = false;
                self.generating = false;
                if !self.cancel_generation.load(Ordering::Relaxed) {
                    let reason = format!("llama-server завершился (код {:?}). Открой журнал рядом с движком.", exit.code());
                    self.error = Some(reason.clone());
                    self.status = "Модель выключена".into();
                }
            }
        }
        if self.runtime_ready && !self.generating && self.settings.auto_stop_minutes > 0
            && self.last_activity.elapsed() >= Duration::from_secs(self.settings.auto_stop_minutes as u64 * 60)
        {
            self.stop_model("Модель выключена по таймеру простоя");
        }
    }

    fn draw_sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("sidebar").exact_width(248.0).resizable(false).frame(egui::Frame::new().fill(PANEL)).show(ctx, |ui| {
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("◉").color(ACCENT).size(24.0).strong());
                ui.vertical(|ui| {
                    ui.label(RichText::new("LocalPC Agent").strong().size(17.0));
                    ui.label(RichText::new("Локальный помощник").color(MUTED).size(11.0));
                });
            });
            ui.add_space(22.0);
            if ui.add_sized([ui.available_width(), 38.0], egui::Button::new(RichText::new("＋  Новый чат").strong())).clicked() {
                self.create_chat();
            }
            ui.add_space(18.0);
            ui.label(RichText::new("ИСТОРИЯ").color(MUTED).size(10.0).strong());
            ui.add_space(6.0);
            ScrollArea::vertical().id_salt("chat_history").show(ui, |ui| {
                let mut selected = None;
                for chat in &self.chats {
                    let active = chat.id == self.active_chat_id;
                    let title = if chat.title.is_empty() { "Новый чат" } else { chat.title.as_str() };
                    let button = egui::Button::new(RichText::new(title).color(if active { Color32::WHITE } else { MUTED }))
                        .fill(if active { CARD } else { Color32::TRANSPARENT })
                        .stroke(egui::Stroke::NONE);
                    if ui.add_sized([ui.available_width(), 34.0], button).clicked() { selected = Some(chat.id.clone()); }
                }
                if let Some(id) = selected { self.active_chat_id = id; }
            });
            ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                ui.add_space(10.0);
                if ui.add_sized([ui.available_width(), 36.0], egui::Button::new("⚙  Настройки модели")).clicked() { self.show_settings = true; }
                if ui.add_sized([ui.available_width(), 36.0], egui::Button::new("▤  Память")).clicked() { self.show_memory = true; }
                ui.add_space(10.0);
                ui.label(RichText::new("Чаты и память хранятся локально").color(MUTED).size(10.0));
            });
        });
    }

    fn draw_topbar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("topbar").frame(egui::Frame::new().fill(PANEL).inner_margin(egui::Margin::symmetric(18, 12))).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Модель").color(MUTED).size(11.0));
                    let file = Path::new(&self.settings.model_path).file_name().and_then(|v| v.to_str()).unwrap_or("не выбрана");
                    ui.label(RichText::new(file).strong().size(14.0));
                });
                ui.separator();
                if self.runtime_ready {
                    ui.label(RichText::new("● ВКЛЮЧЕНА").color(GREEN).strong());
                    if ui.button("■  Выключить модель").clicked() { self.stop_model("Модель выключена пользователем"); }
                } else if self.installing {
                    ui.spinner();
                    if self.start_after_install && ui.button("Не запускать после загрузки").clicked() {
                        self.start_after_install = false;
                    }
                } else if self.runtime_starting {
                    ui.spinner();
                    ui.label(RichText::new("Загрузка модели…").color(ACCENT));
                    if ui.button("Остановить загрузку").clicked() { self.stop_model("Загрузка остановлена пользователем"); }
                } else {
                    ui.label(RichText::new("○ ВЫКЛЮЧЕНА").color(MUTED).strong());
                    if ui.button("▶  Включить модель").clicked() { self.start_model(); }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Выбрать GGUF").clicked() { self.select_model(); }
                });
            });
            ui.add_space(9.0);
            ui.horizontal_wrapped(|ui| {
                metric(ui, "CPU", format!("{:.0}%", self.resources.cpu_percent), None);
                metric(ui, "RAM", format!("{:.1} / {:.1} ГиБ", self.resources.ram_used_gib, self.resources.ram_total_gib), None);
                metric(ui, "llama.cpp", self.resources.model_ram_gib.map(|v| format!("RAM {:.1} ГиБ", v)).unwrap_or_else(|| "не запущен".into()), self.resources.model_cpu_percent.map(|v| format!("CPU {:.0}%", v)));
                metric(ui, "GPU", self.resources.gpu_percent.map(|v| format!("{v:.0}%")).unwrap_or_else(|| "—".into()), match (self.resources.vram_used_gib, self.resources.vram_total_gib) { (Some(a), Some(b)) => Some(format!("VRAM {a:.1}/{b:.1} ГиБ")), _ => None });
                if self.settings.auto_stop_minutes > 0 && self.runtime_ready && !self.generating {
                    let left = Duration::from_secs(self.settings.auto_stop_minutes as u64 * 60).saturating_sub(self.last_activity.elapsed());
                    ui.label(RichText::new(format!("Автоотключение через {} мин", left.as_secs() / 60)).color(MUTED).size(11.0));
                }
            });
        });
    }

    fn draw_chat(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::symmetric(24, 18))).show(ctx, |ui| {
            let Some(chat) = self.active_chat() else { return; };
            if chat.messages.is_empty() {
                ui.vertical_centered(|ui| {
                    ui.add_space(80.0);
                    ui.label(RichText::new("Чем займёмся?").size(30.0).strong());
                    ui.add_space(8.0);
                    ui.label(RichText::new("Модель запускается только по твоей команде и выключается одной кнопкой.").color(MUTED));
                    ui.add_space(18.0);
                    if !self.runtime_ready && !self.runtime_starting {
                        ui.label(RichText::new("Сначала включи модель в верхней панели.").color(ACCENT));
                    }
                });
            } else {
                ScrollArea::vertical().id_salt("messages").stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.set_max_width(850.0);
                        let messages = self.active_chat().map(|c| c.messages.clone()).unwrap_or_default();
                        for message in messages {
                            let is_user = matches!(&message.role, Role::User);
                            let fill = if is_user { Color32::from_rgb(47, 66, 94) } else { CARD };
                            let align = if is_user { egui::Align::RIGHT } else { egui::Align::LEFT };
                            ui.with_layout(Layout::top_down(align), |ui| {
                                egui::Frame::new().fill(fill).corner_radius(egui::CornerRadius::same(12)).inner_margin(egui::Margin::symmetric(14, 11)).show(ui, |ui| {
                                    ui.set_max_width(800.0);
                                    ui.label(RichText::new(if is_user { "Ты" } else { "LocalPC" }).strong().size(11.0).color(if is_user { Color32::from_rgb(174, 202, 242) } else { GREEN }));
                                    ui.add_space(4.0);
                                    ui.label(RichText::new(message.content).size(14.0));
                                });
                                ui.add_space(8.0);
                            });
                        }
                    });
                });
            }
        });
    }

    fn draw_composer(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("composer").frame(egui::Frame::new().fill(PANEL).inner_margin(egui::Margin::symmetric(20, 12))).show(ctx, |ui| {
            if let Some(error) = self.error.clone() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("⚠").color(Color32::from_rgb(236, 173, 90)));
                    ui.label(RichText::new(error).color(Color32::from_rgb(236, 190, 127)));
                    if ui.small_button("Скрыть").clicked() { self.error = None; }
                });
                ui.add_space(6.0);
            }
            egui::Frame::new().fill(CARD).corner_radius(egui::CornerRadius::same(14)).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let edit = ui.add_sized([ui.available_width() - 112.0, 54.0], TextEdit::multiline(&mut self.input)
                        .hint_text(if self.runtime_ready { "Напиши сообщение… (Enter — отправить, Shift+Enter — новая строка)" } else { "Включи модель, чтобы написать ей" })
                        .desired_rows(2));
                    if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift) {
                        self.send_message();
                    }
                    if self.generating {
                        if ui.add_sized([100.0, 44.0], egui::Button::new("■ Стоп")).clicked() {
                            self.stop_model("Модель выключена, ответ остановлен");
                        }
                    } else if ui.add_enabled(self.runtime_ready, egui::Button::new(RichText::new("Отправить ↑").strong()).fill(ACCENT)).clicked() {
                        self.send_message();
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Без Ollama · GGUF напрямую через llama.cpp · модель можно полностью выключить").color(MUTED).size(10.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| { ui.label(RichText::new(&self.status).color(MUTED).size(10.0)); });
            });
        });
    }

    fn draw_memory_window(&mut self, ctx: &egui::Context) {
        if !self.show_memory { return; }
        egui::Window::new("Память помощника").open(&mut self.show_memory).resizable(true).default_size([660.0, 520.0]).show(ctx, |ui| {
            ui.label("Этот Markdown-файл хранится локально и добавляется в начало запроса модели. Он не загружает историю чатов целиком.");
            ui.add_space(8.0);
            ui.add(TextEdit::multiline(&mut self.memory_text).desired_rows(20).desired_width(f32::INFINITY));
            ui.horizontal(|ui| {
                if ui.button("Сохранить память").clicked() {
                    match self.store.save_memory(&self.memory_text) {
                        Ok(()) => self.status = "Память сохранена локально".into(),
                        Err(error) => self.error = Some(error.to_string()),
                    }
                }
                if ui.button("Перечитать файл").clicked() { self.memory_text = self.store.read_memory(); }
            });
        });
    }

    fn draw_settings_window(&mut self, ctx: &egui::Context) {
        if !self.show_settings { return; }
        let mut open = self.show_settings;
        egui::Window::new("Настройки модели").open(&mut open).resizable(false).default_width(620.0).show(ctx, |ui| {
            ui.label(RichText::new("Файлы").strong());
            ui.horizontal(|ui| {
                ui.label("Модель GGUF:");
                ui.add(TextEdit::singleline(&mut self.settings.model_path).desired_width(390.0));
                if ui.button("Обзор…").clicked() { self.select_model(); }
            });
            ui.add_enabled_ui(!self.installing, |ui| ui.horizontal(|ui| {
                ui.label("llama-server:");
                ui.add(TextEdit::singleline(&mut self.settings.llama_server_path).desired_width(390.0));
                if ui.button("Обзор… ").clicked() { self.select_engine(); }
            }));
            ui.add_space(14.0);
            ui.label(RichText::new("Производительность").strong());
            ui.horizontal(|ui| {
                ui.label("Контекст:");
                egui::ComboBox::from_id_salt("context_size").selected_text(format!("{} токенов", self.settings.context_size)).show_ui(ui, |ui| {
                    for value in [1024, 2048, 3072, 4096] { ui.selectable_value(&mut self.settings.context_size, value, format!("{value}")); }
                });
                ui.label("Слоёв на GPU:");
                ui.add(egui::Slider::new(&mut self.settings.gpu_layers, 0..=48).show_value(true));
            });
            ui.label(RichText::new("Модель около 22,6 ГиБ; загрузка потребует много памяти. При нехватке её можно сразу освободить кнопкой «Выключить модель».").color(Color32::from_rgb(236, 190, 127)));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.label("Выключать после простоя:");
                egui::ComboBox::from_id_salt("auto_stop").selected_text(auto_stop_label(self.settings.auto_stop_minutes)).show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.settings.auto_stop_minutes, 5, "5 минут");
                    ui.selectable_value(&mut self.settings.auto_stop_minutes, 15, "15 минут");
                    ui.selectable_value(&mut self.settings.auto_stop_minutes, 30, "30 минут");
                    ui.selectable_value(&mut self.settings.auto_stop_minutes, 0, "Никогда");
                });
            });
            ui.add_space(12.0);
            if self.installing {
                ui.label(&self.status);
            } else if self.runtime_child.is_none() && !self.need_engine {
                self.engine_buttons(ui);
            }
            if ui.button("Сохранить настройки").clicked() {
                match self.store.save_settings(&self.settings) {
                    Ok(()) => self.status = "Настройки сохранены".into(),
                    Err(error) => self.error = Some(error.to_string()),
                }
            }
        });
        self.show_settings = open;
    }
}

impl eframe::App for LocalPcAgent {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_runtime_events();
        self.refresh_runtime_state();
        self.draw_sidebar(ctx);
        self.draw_topbar(ctx);
        self.draw_chat(ctx);
        self.draw_composer(ctx);
        self.draw_memory_window(ctx);
        self.draw_settings_window(ctx);
        self.draw_engine_window(ctx);
        ctx.request_repaint_after(Duration::from_millis(250));
    }
}

impl Drop for LocalPcAgent {
    fn drop(&mut self) { self.stop_model("Приложение закрыто"); }
}

fn metric(ui: &mut egui::Ui, name: &str, value: String, extra: Option<String>) {
    egui::Frame::new().fill(CARD).corner_radius(egui::CornerRadius::same(8)).inner_margin(egui::Margin::symmetric(9, 5)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(name).color(MUTED).size(10.0));
            ui.label(RichText::new(value).strong().size(11.0));
            if let Some(extra) = extra { ui.label(RichText::new(extra).color(MUTED).size(10.0)); }
        });
    });
}

fn auto_stop_label(minutes: u32) -> &'static str {
    match minutes { 5 => "5 минут", 15 => "15 минут", 30 => "30 минут", _ => "Никогда" }
}
