use crate::{journal::Journal, platform::write_atomic};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Chat,
    #[default]
    Ask,
    Auto,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tone {
    #[default]
    Usual,
    Short,
    Detailed,
    Friendly,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Low,
    #[default]
    Usual,
    High,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Look {
    #[default]
    Graphite,
    Black,
    Midnight,
    Light,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub model_path: String,
    /// Файлы моделей, которые пользователь показал сам. Они лежат вне папки приложения.
    pub models: Vec<String>,
    pub llama_server_path: String,
    pub mmproj: String,
    pub context: usize,
    pub auto_stop_minutes: u32,
    pub mode: Mode,
    pub think: bool,
    pub web: bool,
    /// Искать в прошлых чатах, когда о них зашла речь.
    pub recall: bool,
    pub show_thinking: bool,
    pub workspace: String,
    pub pictures: Vec<String>,
    pub wishes: String,
    pub tone: Tone,
    pub depth: Level,
    pub fantasy: Level,
    pub windows: bool,
    pub browser: bool,
    pub pointer: bool,
    pub helpers: usize,
    pub gentle: bool,
    pub preload: bool,
    pub look: Look,
    pub sidebar: bool,
    pub zoom: u32,
    pub stats: bool,
    pub flash: bool,
    /// Строка поверх любой программы.
    pub line: bool,
    /// Работать и тогда, когда окно закрыто.
    pub stay: bool,
    /// Уже рассказали, где искать программу без окна.
    pub stay_told: bool,
    pub phone: bool,
    /// Пускать привязанный телефон и через интернет.
    pub away: bool,
    /// Свой ретранслятор для этого. Пусто — общие серверы iroh.
    pub relay: String,
    pub voice: VoiceSettings,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            model_path: String::new(),
            models: Vec::new(),
            llama_server_path: String::new(),
            mmproj: String::new(),
            context: 0,
            auto_stop_minutes: 15,
            mode: Mode::Ask,
            think: false,
            web: true,
            recall: true,
            show_thinking: true,
            workspace: String::new(),
            pictures: Vec::new(),
            wishes: String::new(),
            tone: Tone::Usual,
            depth: Level::Usual,
            fantasy: Level::Usual,
            windows: true,
            browser: true,
            pointer: true,
            helpers: 3,
            gentle: false,
            preload: true,
            look: Look::Graphite,
            sidebar: true,
            zoom: 100,
            stats: true,
            flash: true,
            line: true,
            stay: true,
            stay_told: false,
            phone: false,
            away: false,
            relay: String::new(),
            voice: VoiceSettings::default(),
        }
    }
}

impl AppSettings {
    pub fn picture_folder(&self) -> &str {
        self.pictures.last().map_or("", String::as_str)
    }

    pub fn keep_pictures_in(&mut self, folder: String) {
        self.pictures.retain(|p| *p != folder);
        self.pictures.push(folder);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Timbre {
    #[default]
    Man,
    Woman,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VoiceKey {
    #[default]
    F9,
    Pause,
    CtrlAltJ,
    Off,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceSettings {
    pub aloud: bool,
    pub timbre: Timbre,
    pub key: VoiceKey,
    pub by_name: bool,
    pub name: String,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            aloud: true,
            timbre: Timbre::Man,
            key: VoiceKey::F9,
            by_name: false,
            name: "Джарвис".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
    System,
    Tool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    #[default]
    Ok,
    Failed,
    Denied,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolResult {
    pub call_id: String,
    pub title: String,
    pub outcome: Outcome,
    #[serde(default)]
    pub observation: bool,
}

/// Сообщение отправил не человек, а расписание.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Planned {
    Task,
    /// Проверка, которая повторяется, пока не случится то, чего ждут.
    Check,
    /// Напоминание: его дописало само приложение.
    Note,
}

/// Почему модель больше не видит это сообщение.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Aside {
    /// Хотела закончить, хотя сделано не всё.
    Early,
    /// Путь, который не привёл к цели.
    Failed,
    /// Важное, что она выписала перед сжатием переписки. Сам текст лежит в `thinking`.
    Notes,
    /// Пришло, пока работа стояла, и к ней не относится.
    Apart,
}

fn is_zero(seconds: &f32) -> bool {
    *seconds == 0.
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: Role,
    pub content: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub thinking: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub thought: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<ToolCall>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<ToolResult>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub added: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub amid: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub spoken: bool,
    /// Спросили из строки поверх чужой программы.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub quick: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planned: Option<Planned>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
    /// Команда только смотрела, возвращать после неё нечего.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub looked: bool,
    /// Приписка приложения для модели, пользователю её не показывают.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub hint: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub undone: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aside: Option<Aside>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub took: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub speed: f32,
    pub created_at: DateTime<Utc>,
}

impl ChatMessage {
    pub fn new(role: Role, content: impl Into<String>) -> Self {
        Self {
            role,
            content: content.into(),
            thinking: String::new(),
            thought: 0.,
            calls: Vec::new(),
            tool: None,
            images: Vec::new(),
            added: false,
            amid: false,
            spoken: false,
            quick: false,
            planned: None,
            notice: None,
            looked: false,
            hint: String::new(),
            undone: String::new(),
            aside: None,
            took: 0.,
            speed: 0.,
            created_at: Utc::now(),
        }
    }

    pub fn is_blank(&self) -> bool {
        self.content.trim().is_empty() && self.calls.is_empty()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Window {
    pub start: usize,
    pub brief: usize,
    pub steps: usize,
    /// Где лежит выписка, которую видит модель.
    pub notes: usize,
    /// Результаты до этого места не поместились и урезаны посередине.
    pub cut: usize,
}

/// Как идёт задача чата.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Goal {
    /// Начата и не закончена. Если помощник ею не занят, значит, её прервали.
    pub open: bool,
    /// Закончена, но не достигнута: об этом сказано в ответе.
    pub missed: bool,
    /// Сколько секунд помощник над ней работал.
    pub spent: f32,
}

impl Goal {
    pub fn unmet(self) -> bool {
        self.open || self.missed
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub wishes: String,
    pub workspace: String,
    pub open: bool,
}

impl Project {
    pub fn blank() -> Self {
        Self { id: Uuid::new_v4().to_string(), open: true, ..Self::default() }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatThread {
    pub id: String,
    pub title: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub messages: Vec<ChatMessage>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub project: String,
    #[serde(default)]
    pub window: Window,
    #[serde(default)]
    pub goal: Goal,
}

impl ChatThread {
    pub fn blank() -> Self {
        let now = Utc::now();
        Self {
            id: Uuid::new_v4().to_string(),
            title: String::new(),
            created_at: now,
            updated_at: now,
            messages: Vec::new(),
            pinned: false,
            project: String::new(),
            window: Window::default(),
            goal: Goal::default(),
        }
    }

    pub fn push(&mut self, message: ChatMessage) {
        if message.role == Role::User && self.title.is_empty() {
            let line = message.content.lines().find(|l| !l.trim().is_empty());
            self.title = crate::text::clip(line.unwrap_or("Картинка").trim(), 40);
        }
        self.updated_at = Utc::now();
        self.messages.push(message);
    }

    pub fn markdown(&self) -> String {
        let mut text = format!("# {}\n", self.title);
        for m in &self.messages {
            match (m.role, &m.tool) {
                (Role::User, _) => text.push_str(&format!("\n## Вы\n\n{}\n", m.content.trim())),
                (Role::Assistant, _) if !m.content.trim().is_empty() => {
                    text.push_str(&format!("\n## Помощник\n\n{}\n", m.content.trim()))
                }
                (Role::Tool, Some(tool)) => text.push_str(&format!("\n- {}\n", tool.title)),
                _ => (),
            }
        }
        text
    }

    pub fn contains(&self, query: &str) -> bool {
        self.title.to_lowercase().contains(query)
            || self
                .messages
                .iter()
                .filter(|m| matches!(m.role, Role::User | Role::Assistant))
                .any(|m| m.content.to_lowercase().contains(query))
    }
}

pub struct AppStore {
    /// Какими были файлы до каждой задачи.
    pub journal: Journal,
    root: PathBuf,
    pictures: Vec<PathBuf>,
}

impl AppStore {
    pub fn open(root: PathBuf) -> Result<Self> {
        for dir in ["chats", "images"] {
            fs::create_dir_all(root.join(dir)).with_context(|| {
                format!("Нет доступа к {}. Переместите приложение в обычную папку.", root.display())
            })?;
        }
        crate::platform::hide(&root.join("chats"));
        Ok(Self { journal: Journal::new(root.join("undo")), root, pictures: Vec::new() })
    }

    /// Навыки, которым помощника научил сам пользователь.
    pub fn skills(&self) -> PathBuf {
        self.root.join("skills")
    }

    pub fn load_settings(&self) -> AppSettings {
        fs::read(self.root.join("settings.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<()> {
        write_atomic(&self.root.join("settings.json"), &serde_json::to_vec_pretty(settings)?)
    }

    pub fn load_projects(&self) -> Vec<Project> {
        let path = self.root.join("projects.json");
        let Ok(bytes) = fs::read(&path) else { return Vec::new() };
        serde_json::from_slice(&bytes).unwrap_or_else(|_| {
            let _ = fs::rename(&path, path.with_extension("json.broken"));
            Vec::new()
        })
    }

    pub fn save_projects(&self, projects: &[Project]) -> Result<()> {
        write_atomic(&self.root.join("projects.json"), &serde_json::to_vec_pretty(projects)?)
    }

    pub fn load_chats(&self) -> (Vec<ChatThread>, usize) {
        let mut chats = Vec::new();
        let mut broken = 0;
        for entry in fs::read_dir(self.root.join("chats")).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|x| x != "json") {
                continue;
            }
            let Ok(bytes) = fs::read(&path) else { continue };
            match serde_json::from_slice::<ChatThread>(&bytes) {
                Ok(chat) if !chat.messages.is_empty() => chats.push(chat),
                Ok(_) => (),
                Err(_) => {
                    broken += 1;
                    let _ = fs::rename(&path, path.with_extension("json.broken"));
                }
            }
        }
        chats.sort_by_key(|chat| std::cmp::Reverse(chat.updated_at));
        (chats, broken)
    }

    fn chat_path(&self, id: &str) -> Result<PathBuf> {
        let id = Uuid::parse_str(id).context("Некорректный ID чата")?;
        Ok(self.root.join("chats").join(format!("{id}.json")))
    }

    pub fn save_chat(&self, chat: &ChatThread) -> Result<()> {
        write_atomic(&self.chat_path(&chat.id)?, &serde_json::to_vec_pretty(chat)?)
    }

    pub fn delete_chat(&self, chat: &ChatThread) -> Result<()> {
        let path = self.chat_path(&chat.id)?;
        self.journal.forget(&chat.id);
        if path.exists() {
            fs::remove_file(path).context("Не удалось удалить файл истории")?;
        }
        for name in chat.messages.iter().flat_map(|m| &m.images) {
            if let Some(path) = self.image_path(name) {
                let _ = fs::remove_file(path);
            }
        }
        Ok(())
    }

    pub fn keep_pictures_in(&mut self, folders: &[String]) {
        self.pictures = folders
            .iter()
            .map(|p| if p.is_empty() { self.root.join("images") } else { PathBuf::from(p) })
            .collect();
    }

    pub fn picture_folder(&self) -> PathBuf {
        self.pictures.last().cloned().unwrap_or_else(|| self.root.join("images"))
    }

    pub fn save_image(&self, bytes: &[u8]) -> Result<String> {
        let ext = if bytes.starts_with(b"\x89PNG") { "png" } else { "jpg" };
        let id = Uuid::new_v4().simple().to_string();
        let day = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S");
        let name = format!("{day}_{}.{ext}", &id[..8]);
        let folder = self.picture_folder();
        let saved = fs::create_dir_all(&folder)
            .map_err(Into::into)
            .and_then(|()| write_atomic(&folder.join(&name), bytes));
        if saved.is_err() {
            write_atomic(&self.root.join("images").join(&name), bytes)?;
        }
        Ok(name)
    }

    pub fn image_path(&self, name: &str) -> Option<PathBuf> {
        let (stem, ext) = name.split_once('.')?;
        let own = (16..64).contains(&stem.len())
            && stem.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
        if !own || !matches!(ext, "png" | "jpg") {
            return None;
        }
        let mut known = self.pictures.iter().rev().map(|p| p.join(name));
        Some(known.find(|p| p.is_file()).unwrap_or_else(|| self.root.join("images").join(name)))
    }

    pub fn schedule_path(&self) -> PathBuf {
        self.root.join("schedule.json")
    }

    pub fn memory_path(&self) -> PathBuf {
        self.root.join("memory.md")
    }

    pub fn read_memory(&self) -> String {
        fs::read_to_string(self.memory_path()).unwrap_or_default()
    }

    pub fn save_memory(&self, content: &str) -> Result<()> {
        write_atomic(&self.memory_path(), content.as_bytes())
    }
}

pub fn remember(path: &Path, note: &str) -> Result<()> {
    let mut memory = fs::read_to_string(path).unwrap_or_default();
    let note = note.split_whitespace().collect::<Vec<_>>().join(" ");
    anyhow::ensure!(!note.is_empty(), "Пустая запись");
    if memory.lines().any(|l| l.trim_start_matches("- ") == note) {
        return Ok(());
    }
    if !memory.is_empty() && !memory.ends_with('\n') {
        memory.push('\n');
    }
    memory.push_str(&format!("- {note}\n"));
    write_atomic(path, memory.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> AppStore {
        AppStore::open(std::env::temp_dir().join(Uuid::new_v4().to_string())).unwrap()
    }

    #[test]
    fn reads_chats_and_settings_of_the_previous_version() {
        let s = store();
        let id = Uuid::new_v4();
        let old = format!(
            r#"{{"id":"{id}","title":"Старый","created_at":"2026-12-19T00:00:00Z","updated_at":"2026-12-19T00:00:00Z",
            "messages":[{{"role":"user","content":"привет","interrupted":false,"created_at":"2026-12-19T00:00:00Z"}}],
            "checkpoint":{{"task":"x","steps":3}}}}"#
        );
        fs::write(s.root.join(format!("chats/{id}.json")), old).unwrap();
        fs::write(
            s.root.join("settings.json"),
            r#"{"model_path":"D:\\m.gguf","manual":true,"context_size":1024,"gpu_layers":9,"auto_stop_minutes":30}"#,
        )
        .unwrap();
        let (chats, broken) = s.load_chats();
        assert_eq!((chats.len(), broken), (1, 0));
        assert_eq!(chats[0].messages[0].content, "привет");
        let settings = s.load_settings();
        assert_eq!(settings.model_path, r"D:\m.gguf");
        assert_eq!((settings.context, settings.auto_stop_minutes), (0, 30));
        assert!(settings.web && settings.show_thinking && !settings.think);
        assert!(settings.windows && settings.browser && settings.pointer && settings.preload && !settings.gentle);
        assert_eq!((settings.helpers, settings.zoom), (3, 100));
        assert!(!chats[0].pinned && chats[0].messages[0].took == 0.);
    }

    #[test]
    fn a_chat_can_be_found_and_saved_as_text() {
        let mut chat = ChatThread::blank();
        chat.push(ChatMessage::new(Role::User, "Как варить Борщ?"));
        chat.push(ChatMessage::new(Role::Assistant, ""));
        chat.push(ChatMessage::new(Role::Assistant, "Начните со **свёклы**."));
        assert!(chat.contains("борщ") && chat.contains("свёклы") && !chat.contains("плов"));
        assert_eq!(
            chat.markdown(),
            "# Как варить Борщ?\n\n## Вы\n\nКак варить Борщ?\n\n## Помощник\n\nНачните со **свёклы**.\n"
        );
    }

    #[test]
    fn projects_survive_a_restart() {
        let s = store();
        assert!(s.load_projects().is_empty());
        let site = Project { name: "Сайт".into(), wishes: "Пиши коротко".into(), ..Project::blank() };
        let mut chat = ChatThread::blank();
        chat.project = site.id.clone();
        chat.push(ChatMessage::new(Role::User, "Привет"));
        s.save_chat(&chat).unwrap();
        s.save_projects(std::slice::from_ref(&site)).unwrap();
        assert_eq!(s.load_projects(), std::slice::from_ref(&site));
        assert_eq!(s.load_chats().0[0].project, site.id);
        let path = s.root.join("projects.json");
        fs::write(&path, b"[{").unwrap();
        assert!(s.load_projects().is_empty() && path.with_extension("json.broken").exists());
    }

    #[test]
    fn broken_chat_is_kept_aside_and_reported() {
        let s = store();
        let path = s.root.join(format!("chats/{}.json", Uuid::new_v4()));
        fs::write(&path, b"{\"id\":").unwrap();
        assert_eq!(s.load_chats().1, 1);
        assert!(!path.exists() && path.with_extension("json.broken").exists());
        assert_eq!(s.load_chats().1, 0);
    }

    #[test]
    fn image_names_cannot_leave_the_folder() {
        let s = store();
        let name = s.save_image(b"\x89PNG....").unwrap();
        assert!(s.image_path(&name).unwrap().is_file());
        for bad in ["../settings.json", "a.png", r"..\x.png", "C:\\x.png", "../../../../../../secret.png"] {
            assert!(s.image_path(bad).is_none(), "{bad}");
        }
        assert!(s.image_path(&format!("{}.jpg", Uuid::new_v4())).is_some());
    }

    #[test]
    fn pictures_move_to_the_chosen_folder_and_old_ones_stay_found() {
        let mut s = store();
        let mut settings = AppSettings::default();
        let old = s.save_image(b"\x89PNG....").unwrap();
        let chosen = s.root.join("другой диск/Картинки");
        settings.keep_pictures_in(chosen.to_string_lossy().into_owned());
        s.keep_pictures_in(&settings.pictures);
        let new = s.save_image(b"\x89PNG....").unwrap();
        assert!(chosen.join(&new).is_file() && s.image_path(&new).unwrap().starts_with(&chosen));
        assert!(s.image_path(&old).unwrap().is_file());
        settings.keep_pictures_in(String::new());
        settings.keep_pictures_in(String::new());
        assert_eq!((settings.pictures.len(), settings.picture_folder()), (2, ""));
        s.keep_pictures_in(&settings.pictures);
        assert_eq!(s.picture_folder(), s.root.join("images"));
        assert!(s.image_path(&new).unwrap().is_file());
        let gone = s.root.join("нет");
        fs::write(&gone, b"").unwrap();
        s.keep_pictures_in(&[gone.to_string_lossy().into_owned()]);
        let kept = s.save_image(b"\x89PNG....").unwrap();
        assert!(s.image_path(&kept).unwrap().starts_with(s.root.join("images")));
    }

    #[test]
    fn memory_appends_single_line_facts_without_duplicates() {
        let s = store();
        remember(&s.memory_path(), "любит\nкраткие ответы").unwrap();
        remember(&s.memory_path(), "любит краткие ответы").unwrap();
        assert_eq!(s.read_memory(), "- любит краткие ответы\n");
    }
}
