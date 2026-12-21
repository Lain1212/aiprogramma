use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::{
    env, fs,
    fs::OpenOptions,
    io::Write,
    path::{Component, Path, PathBuf},
};

const START: &str = "<localpc_tool>";
const END: &str = "</localpc_tool>";
const MAX_TEXT_BYTES: u64 = 32 * 1024;
const MAX_READ_LINES: usize = 180;

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum ToolCall {
    CreateDirectory { path: String },
    ListDirectory { path: String },
    ReadFile { path: String },
    WriteFile { path: String, content: String },
    RenamePath { from: String, to: String },
    DeletePath { path: String },
}

pub fn parse_tool_call(text: &str) -> Result<Option<ToolCall>> {
    let Some(start) = text.find(START) else {
        if text.contains(END) {
            bail!("Найден закрывающий маркер без начала команды");
        }
        return Ok(None);
    };
    let body_start = start + START.len();
    let relative_end = text[body_start..]
        .find(END)
        .context("Команда агента не закрыта маркером </localpc_tool>")?;
    let end = body_start + relative_end;
    if text[end + END.len()..].contains(START) {
        bail!("В одном ответе допускается только один вызов инструмента");
    }
    if text[body_start..end].len() > 256 * 1024 {
        bail!("Команда инструмента слишком большая");
    }
    let json = text[body_start..end].trim();
    let call = serde_json::from_str(json).context("Некорректный JSON вызова инструмента")?;
    Ok(Some(call))
}

impl ToolCall {
    /// Read-only operations are safe to run without an extra confirmation.
    /// Any operation that changes the filesystem must be explicitly approved.
    pub fn requires_confirmation(&self) -> bool {
        !matches!(self, Self::ListDirectory { .. } | Self::ReadFile { .. })
    }

    pub fn summary(&self) -> String {
        match self {
            Self::CreateDirectory { path } => {
                format!("Создать папку:\n{}", display_path(path))
            }
            Self::ListDirectory { path } => {
                format!("Показать содержимое папки:\n{}", display_path(path))
            }
            Self::ReadFile { path } => {
                format!("Прочитать текстовый файл:\n{}", display_path(path))
            }
            Self::WriteFile { path, content } => format!(
                "Создать новый файл:\n{}\nРазмер содержимого: {} байт",
                display_path(path),
                content.len()
            ),
            Self::RenamePath { from, to } => format!(
                "Переименовать или переместить:\n{}\n→ {}",
                display_path(from),
                display_path(to)
            ),
            Self::DeletePath { path } => format!(
                "Удалить файл или пустую папку:\n{}",
                display_path(path)
            ),
        }
    }

    pub fn execute(&self) -> Result<String> {
        match self {
            Self::CreateDirectory { path } => {
                let target = checked_path(path)?;
                if target.exists() {
                    bail!("Путь уже существует: {}", target.display());
                }
                fs::create_dir_all(&target)
                    .with_context(|| format!("Не удалось создать папку {}", target.display()))?;
                Ok(format!("Папка создана: {}", target.display()))
            }
            Self::ListDirectory { path } => {
                let target = checked_path(path)?;
                if !target.is_dir() {
                    bail!("Это не папка: {}", target.display());
                }
                let mut entries = fs::read_dir(&target)
                    .with_context(|| format!("Не удалось прочитать {}", target.display()))?
                    .filter_map(std::result::Result::ok)
                    .map(|entry| {
                        let name = entry.file_name().to_string_lossy().into_owned();
                        let kind = if entry.file_type().is_ok_and(|t| t.is_dir()) {
                            "[ПАПКА]"
                        } else {
                            "[ФАЙЛ]"
                        };
                        format!("{kind} {name}")
                    })
                    .collect::<Vec<_>>();
                entries.sort();
                let total = entries.len();
                entries.truncate(100);
                if entries.is_empty() {
                    return Ok(format!("Папка пуста: {}", target.display()));
                }
                Ok(format!(
                    "Содержимое {} (показано {} из {}):\n{}",
                    target.display(),
                    entries.len(),
                    total,
                    entries.join("\n")
                ))
            }
            Self::ReadFile { path } => {
                let target = checked_path(path)?;
                if !target.is_file() {
                    bail!("Это не файл: {}", target.display());
                }
                let size = fs::metadata(&target)?.len();
                if size > MAX_TEXT_BYTES {
                    bail!("Файл больше 32 КиБ. Чтобы изучить его, сначала запроси список файлов или используй чтение меньшего файла.");
                }
                let content = fs::read_to_string(&target)
                    .with_context(|| format!("Не удалось прочитать текстовый файл {}", target.display()))?;
                let lines = content.lines().collect::<Vec<_>>();
                let shown = lines.iter().take(MAX_READ_LINES).copied().collect::<Vec<_>>();
                let suffix = if lines.len() > shown.len() {
                    format!("\n\n[Файл сокращён: показано {} из {} строк. Запроси нужный фрагмент отдельно.]", shown.len(), lines.len())
                } else { String::new() };
                Ok(format!("Содержимое {}:\n{}{}", target.display(), shown.join("\n"), suffix))
            }
            Self::WriteFile { path, content } => {
                if content.len() as u64 > MAX_TEXT_BYTES {
                    bail!("Создание файлов больше 128 КиБ пока отключено.");
                }
                let target = checked_path(path)?;
                let parent = target.parent().context("У файла не указана родительская папка")?;
                if !parent.is_dir() {
                    bail!("Родительская папка не существует: {}", parent.display());
                }
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&target)
                    .with_context(|| format!("Не удалось создать файл {} (возможно, он уже существует)", target.display()))?;
                file.write_all(content.as_bytes())?;
                Ok(format!("Файл создан: {}", target.display()))
            }
            Self::RenamePath { from, to } => {
                let source = checked_path(from)?;
                let destination = checked_path(to)?;
                if !source.exists() {
                    bail!("Исходный путь не существует: {}", source.display());
                }
                reject_root(&source)?;
                if destination.exists() {
                    bail!("Целевой путь уже существует: {}", destination.display());
                }
                let parent = destination.parent().context("Не указана целевая папка")?;
                if !parent.is_dir() {
                    bail!("Целевая папка не существует: {}", parent.display());
                }
                fs::rename(&source, &destination).with_context(|| {
                    format!("Не удалось переместить {} в {}", source.display(), destination.display())
                })?;
                Ok(format!("Перемещено:\n{}\n→ {}", source.display(), destination.display()))
            }
            Self::DeletePath { path } => {
                let target = checked_path(path)?;
                if !target.exists() {
                    bail!("Путь не существует: {}", target.display());
                }
                reject_root(&target)?;
                if target.is_dir() {
                    fs::remove_dir(&target).with_context(|| {
                        format!("Не удалось удалить папку {}. Удалять непустые папки пока запрещено.", target.display())
                    })?;
                } else {
                    fs::remove_file(&target)
                        .with_context(|| format!("Не удалось удалить файл {}", target.display()))?;
                }
                Ok(format!("Удалено: {}", target.display()))
            }
        }
    }
}

fn display_path(raw: &str) -> String {
    expand_path(raw)
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| raw.to_owned())
}

fn expand_path(raw: &str) -> Result<PathBuf> {
    let profile = env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .context("Не удалось определить папку профиля Windows (USERPROFILE)")?;
    let profile_text = profile.to_string_lossy();
    let one_drive = env::var_os("OneDrive").map(PathBuf::from);
    let desktop = one_drive
        .as_ref()
        .map(|p| p.join("Desktop"))
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| profile.join("Desktop"));
    let documents = one_drive
        .as_ref()
        .map(|p| p.join("Documents"))
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| profile.join("Documents"));
    let downloads = profile.join("Downloads");

    let mut value = raw.trim().to_owned();
    value = value
        .replace("{USERPROFILE}", profile_text.as_ref())
        .replace("%USERPROFILE%", profile_text.as_ref())
        .replace("{DESKTOP}", &desktop.to_string_lossy())
        .replace("%DESKTOP%", &desktop.to_string_lossy())
        .replace("{DOCUMENTS}", &documents.to_string_lossy())
        .replace("{DOWNLOADS}", &downloads.to_string_lossy());
    if value == "~" {
        value = profile_text.into_owned();
    } else if let Some(rest) = value.strip_prefix("~/").or_else(|| value.strip_prefix("~\\")) {
        value = profile.join(rest).to_string_lossy().into_owned();
    }

    let path = PathBuf::from(value);
    if !path.is_absolute() {
        bail!("Нужен абсолютный путь или один из плейсхолдеров {{DESKTOP}}, {{DOCUMENTS}}, {{DOWNLOADS}}, {{USERPROFILE}}");
    }
    if path.components().any(|component| matches!(component, Component::ParentDir)) {
        bail!("Относительные переходы '..' в путях запрещены");
    }
    Ok(path)
}

fn allowed_roots() -> Result<Vec<PathBuf>> {
    let profile = env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .context("Не удалось определить USERPROFILE")?;
    let mut roots = vec![fs::canonicalize(&profile)
        .with_context(|| format!("Не найдена папка профиля {}", profile.display()))?];
    if let Ok(exe) = env::current_exe()
        && let Some(parent) = exe.parent()
        && let Ok(root) = fs::canonicalize(parent)
        && !roots.contains(&root)
    {
        roots.push(root);
    }

    // Allow the user's LocalPC Agent workspace without granting access to the whole D: drive.
    // Override this exact workspace path with LOCALPC_AGENT_WORKSPACE if needed.
    let workspace = env::var_os("LOCALPC_AGENT_WORKSPACE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"D:\AI\LocalPC-Agent"));
    if workspace.is_dir()
        && let Ok(root) = fs::canonicalize(&workspace)
        && !roots.contains(&root)
    {
        roots.push(root);
    }
    Ok(roots)
}

fn checked_path(raw: &str) -> Result<PathBuf> {
    let path = expand_path(raw)?;
    let mut ancestor = path.as_path();
    while !ancestor.exists() {
        ancestor = ancestor
            .parent()
            .context("Не удалось найти существующую родительскую папку")?;
    }
    let canonical_ancestor = fs::canonicalize(ancestor)
        .with_context(|| format!("Не удалось проверить путь {}", ancestor.display()))?;
    let roots = allowed_roots()?;
    if !roots.iter().any(|root| canonical_ancestor.starts_with(root)) {
        bail!(
            "Доступ разрешён внутри профиля пользователя, папки приложения или настроенной рабочей папки ({}). Запрошено: {}",
            roots.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", "),
            path.display()
        );
    }
    if path.exists() {
        let canonical = fs::canonicalize(&path)?;
        if !roots.iter().any(|root| canonical.starts_with(root)) {
            bail!("Путь через символическую ссылку выходит за пределы разрешённых папок");
        }
    }
    Ok(path)
}

fn reject_root(path: &Path) -> Result<()> {
    let canonical = fs::canonicalize(path)?;
    if allowed_roots()?.iter().any(|root| canonical == *root) {
        bail!("Нельзя удалять или перемещать корневые папки приложения и профиля пользователя");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_only_a_single_tool_call() {
        let parsed = parse_tool_call(
            r#"<localpc_tool>{"action":"create_directory","path":"{DESKTOP}\\тестовая"}</localpc_tool>"#,
        )
        .unwrap();
        assert!(matches!(parsed, Some(ToolCall::CreateDirectory { .. })));
        assert!(parse_tool_call(
            r#"Начну с изучения структуры проекта.
<localpc_tool>{"action":"list_directory","path":"D:\\AI\\LocalPC-Agent"}</localpc_tool>
Сейчас продолжу."#
        )
        .unwrap()
        .is_some());
        assert!(parse_tool_call("Обычный ответ без инструмента")
            .unwrap()
            .is_none());
    }

    #[test]
    fn accepts_preamble_but_rejects_unknown_actions() {
        assert!(parse_tool_call(
            r#"Сейчас создам <localpc_tool>{"action":"create_directory","path":"{DESKTOP}\\x"}</localpc_tool>"#
        )
        .unwrap()
        .is_some());
        assert!(parse_tool_call(
            r#"<localpc_tool>{"action":"execute_shell","command":"whoami"}</localpc_tool>"#
        )
        .is_err());
    }
}
