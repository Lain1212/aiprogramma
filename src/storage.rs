use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub const DATA_ROOT: &str = r"D:\AI\Projects\LocalPC-Agent\UserData";
pub const APP_ROOT: &str = r"D:\AI\Программы\LocalPC-Agent";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub model_path: String,
    pub mmproj: String,
    pub vision_disabled: bool,
    pub llama_server_path: String,
    pub manual: bool,
    pub context_size: usize,
    pub gpu_layers: usize,
    pub auto_stop_minutes: u32,
}

impl Default for AppSettings {
    fn default() -> Self {
        let model_path = preferred_qwen4()
            .or_else(find_first_gguf)
            .unwrap_or_default();
        Self {
            model_path,
            mmproj: String::new(),
            vision_disabled: false,
            llama_server_path: String::new(),
            manual: false,
            context_size: 8192,
            gpu_layers: 0,
            auto_stop_minutes: 15,
        }
    }
}

impl AppSettings {
    pub fn select_gguf(&mut self, model: &Path) {
        if Path::new(&self.model_path) != model {
            self.mmproj.clear();
            self.vision_disabled = false;
        }
        self.model_path = model.to_string_lossy().into_owned();
        self.find_projector();
    }

    pub fn find_projector(&mut self) {
        if !self.vision_disabled
            && (self.mmproj.trim().is_empty() || !Path::new(self.mmproj.trim()).is_file())
            && let Some(path) =
                crate::projector::discover(Path::new(self.model_path.trim().trim_matches('"')))
        {
            self.mmproj = path.to_string_lossy().into_owned();
        }
    }
}

fn preferred_qwen4() -> Option<String> {
    let first = "Qwen4-35B-A3B-Uncensored-AD-IQ2_XS-00001-of-00002.gguf";
    let roots = [
        std::env::current_exe()
            .ok()
            .map(|p| p.with_file_name("Models")),
        Some(PathBuf::from(r"D:\Нейронки")),
        std::env::var_os("USERPROFILE")
            .map(|p| PathBuf::from(p).join("Desktop/codex/Qwen4-35B-A3B/models")),
    ];
    roots
        .into_iter()
        .flatten()
        .map(|dir| dir.join(first))
        .find(|path| path.is_file())
        .map(|p| p.display().to_string())
}

fn find_first_gguf() -> Option<String> {
    let root = Path::new(r"D:\Нейронки");
    let entries = fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if name.ends_with(".gguf")
            && !name.starts_with("mmproj")
            && (name.contains("00001-of-") || !name.contains("-00002-of-"))
        {
            return Some(entry.path().to_string_lossy().to_string());
        }
    }
    None
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
    System,
}

impl Role {
    pub fn as_api_role(&self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::System => "system",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: Role,
    pub content: String,
    #[serde(default)]
    pub interrupted: bool,
    pub created_at: DateTime<Utc>,
}

impl ChatMessage {
    pub fn new(role: Role, content: impl Into<String>) -> Self {
        Self {
            role,
            interrupted: false,
            content: content.into(),
            created_at: Utc::now(),
        }
    }
}

/// No credentials, permissions, pending input commands or images are restored.
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Checkpoint {
    pub task: String,
    pub plan: String,
    pub notes: String,
    pub steps: usize,
    pub status: String,
    pub unverified: bool,
    pub verify_save: bool,
    pub desktop: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatThread {
    pub id: String,
    pub title: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub messages: Vec<ChatMessage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint: Option<Checkpoint>,
}

impl ChatThread {
    pub fn blank() -> Self {
        let now = Utc::now();
        Self {
            id: Uuid::new_v4().to_string(),
            title: "Новый чат".into(),
            created_at: now,
            updated_at: now,
            messages: Vec::new(),
            checkpoint: None,
        }
    }

    pub fn add_message(&mut self, message: ChatMessage) {
        if matches!(message.role, Role::User)
            && self.messages.iter().all(|m| !matches!(m.role, Role::User))
        {
            self.title = message.content.chars().take(36).collect::<String>();
            if message.content.chars().count() > 36 {
                self.title.push('…');
            }
        }
        self.updated_at = Utc::now();
        self.messages.push(message);
    }
}

pub struct AppStore {
    pub chats_dir: PathBuf,
    pub memory_path: PathBuf,
    pub settings_path: PathBuf,
}

impl AppStore {
    pub fn new() -> Result<Self> {
        let legacy = PathBuf::from(DATA_ROOT);
        let root = if legacy.exists() {
            legacy
        } else {
            PathBuf::from(std::env::var_os("LOCALAPPDATA").context("Нет LOCALAPPDATA")?)
                .join("LocalPC-Agent")
                .join("UserData")
        };
        let chats_dir = root.join("chats");
        fs::create_dir_all(&chats_dir).context("Не удалось создать папку истории")?;
        let memory_path = root.join("memory.md");
        let settings_path = root.join("settings.json");
        if !memory_path.exists() {
            fs::write(
                &memory_path,
                "# Память LocalPC Agent\n\nДобавляй сюда факты и предпочтения, которые помощник должен помнить между чатами.\n",
            )?;
        }
        Ok(Self {
            chats_dir,
            memory_path,
            settings_path,
        })
    }

    pub fn load_settings(&self) -> AppSettings {
        fs::read(&self.settings_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<AppSettings>(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(settings)?;
        fs::write(&self.settings_path, bytes).context("Не удалось сохранить настройки")
    }

    pub fn load_chats(&self) -> Vec<ChatThread> {
        let mut chats = fs::read_dir(&self.chats_dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| fs::read(entry.path()).ok())
            .filter_map(|bytes| serde_json::from_slice::<ChatThread>(&bytes).ok())
            .collect::<Vec<_>>();
        chats.sort_by_key(|chat| std::cmp::Reverse(chat.updated_at));
        chats
    }

    pub fn save_chat(&self, chat: &ChatThread) -> Result<()> {
        let id = Uuid::parse_str(&chat.id)?;
        let path = self.chats_dir.join(format!("{id}.json"));
        let bytes = serde_json::to_vec_pretty(chat)?;
        fs::write(path, bytes).context("Не удалось сохранить чат")
    }

    pub fn delete_chat(&self, id: &str) -> Result<()> {
        let id = Uuid::parse_str(id).context("Некорректный ID чата")?;
        let path = self.chats_dir.join(format!("{id}.json"));
        if path.exists() {
            fs::remove_file(path).context("Не удалось удалить файл истории")?;
        }
        Ok(())
    }

    pub fn read_memory(&self) -> String {
        fs::read_to_string(&self.memory_path).unwrap_or_default()
    }

    pub fn save_memory(&self, content: &str) -> Result<()> {
        fs::write(&self.memory_path, content).context("Не удалось сохранить память")
    }

    pub fn append_memory_note(&self, note: &str) -> Result<()> {
        let mut memory = self.read_memory();
        if !memory.ends_with('\n') {
            memory.push('\n');
        }
        memory.push_str(&format!(
            "\n## {}\n{}\n",
            Utc::now().format("%Y-%m-%d %H:%M"),
            note.trim()
        ));
        self.save_memory(&memory)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn choosing_the_same_file_preserves_a_manual_projector() {
        let model = Path::new(r"C:\models\Qwen4-35B-A3B-IQ2_XS.gguf");
        let mut settings = AppSettings {
            model_path: model.display().to_string(),
            mmproj: "custom.gguf".into(),
            ..Default::default()
        };
        settings.select_gguf(model);
        assert_eq!(settings.mmproj, "custom.gguf");
        settings.select_gguf(Path::new(r"C:\models\other.gguf"));
        assert!(settings.mmproj.is_empty());
    }

    #[test]
    fn default_settings_use_8192_context() {
        assert_eq!(AppSettings::default().context_size, 8192);
    }
}
