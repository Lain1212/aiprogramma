use crate::computer::DesktopAction;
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
const MAX_READ_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_READ_LINES: usize = 180;

fn default_read_start_line() -> usize {
    1
}
fn default_read_line_count() -> usize {
    120
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum ToolCall {
    Desktop {
        command: DesktopAction,
        #[serde(default)]
        reason: String,
    },
    VerifyFile {
        path: String,
        #[serde(default)]
        contains: Vec<String>,
    },
    CreateDirectory {
        path: String,
    },
    ListDirectory {
        path: String,
    },
    ReadFile {
        path: String,
        #[serde(default = "default_read_start_line")]
        start_line: usize,
        #[serde(default = "default_read_line_count")]
        max_lines: usize,
    },
    WriteFile {
        path: String,
        content: String,
    },
    RenamePath {
        from: String,
        to: String,
    },
    DeletePath {
        path: String,
    },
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
    // Small GGUF models sometimes duplicate the tag delimiter after a
    // complete JSON object. No other trailing text or second call is legal.
    let json = json.strip_suffix('>').unwrap_or(json).trim_end();
    // Local models may emit either a nested command or a flat action.
    // Both must deserialize into the same closed type before authorization.
    let json = json
        .strip_prefix("```json")
        .and_then(|v| v.strip_suffix("```"))
        .unwrap_or(json)
        .trim();
    if let Ok(call) = serde_json::from_str::<ToolCall>(json) {
        return Ok(Some(call));
    }
    let mut value: serde_json::Value =
        serde_json::from_str(json).context("Некорректный JSON вызова инструмента")?;
    if let Some(op) = value["action"]
        .as_str()
        .map(|s| s.strip_prefix("desktop_").unwrap_or(s))
        .map(str::to_owned)
        && let Some(fields) = value.as_object_mut()
    {
        if fields.contains_key("op") || fields.contains_key("command") {
            bail!("Неоднозначная команда рабочего стола")
        }
        fields.remove("action");
        let reason = fields
            .remove("reason")
            .unwrap_or_else(|| serde_json::json!(""));
        fields.insert("op".into(), op.into());
        value = serde_json::json!({"action":"desktop","reason":reason,"command":fields});
    }
    let call = serde_json::from_value(value).context("Недопустимый вызов инструмента")?;
    Ok(Some(call))
}

impl ToolCall {
    /// Read-only operations are safe to run without an extra confirmation.
    /// Any operation that changes the filesystem must be explicitly approved.
    pub fn requires_confirmation(&self) -> bool {
        match self {
            Self::Desktop { command, .. } => command.needs_confirmation() || command.advanced(),
            Self::ListDirectory { .. } | Self::ReadFile { .. } | Self::VerifyFile { .. } => false,
            _ => true,
        }
    }

    pub fn summary(&self) -> String {
        match self {
            Self::Desktop { command, .. } => command.summary(),
            Self::VerifyFile { path, .. } => format!("Проверить файл {}", display_path(path)),
            Self::CreateDirectory { path } => {
                format!("Создать папку:\n{}", display_path(path))
            }
            Self::ListDirectory { path } => {
                format!("Показать содержимое папки:\n{}", display_path(path))
            }
            Self::ReadFile {
                path,
                start_line,
                max_lines,
            } => {
                let first = (*start_line).max(1);
                let count = (*max_lines).clamp(1, MAX_READ_LINES);
                format!(
                    "Прочитать текстовый файл:\n{}\nСтроки: {}–{}",
                    display_path(path),
                    first,
                    first.saturating_add(count - 1)
                )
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
            Self::DeletePath { path } => {
                format!("Удалить файл или пустую папку:\n{}", display_path(path))
            }
        }
    }

    pub fn execute(&self) -> Result<String> {
        match self {
            Self::Desktop { .. } => bail!("Требуется активный Computer Use и проверка разрешения"),
            Self::VerifyFile { path, contains } => verify_file(&checked_path(path)?, contains),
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
            Self::ReadFile {
                path,
                start_line,
                max_lines,
            } => {
                let target = checked_path(path)?;
                if !target.is_file() {
                    bail!("Это не файл: {}", target.display());
                }
                let size = fs::metadata(&target)?.len();
                if size > MAX_READ_FILE_BYTES {
                    bail!(
                        "Файл больше 2 МиБ. Используй поиск по структуре проекта или выбери файл меньшего размера."
                    );
                }
                let content = fs::read_to_string(&target).with_context(|| {
                    format!("Не удалось прочитать текстовый файл {}", target.display())
                })?;
                let lines = content.lines().collect::<Vec<_>>();
                let first = (*start_line).max(1);
                let limit = (*max_lines).clamp(1, MAX_READ_LINES);
                if first > lines.len() {
                    return Ok(format!(
                        "В файле {} всего {} строк; строка {} за пределами файла.",
                        target.display(),
                        lines.len(),
                        first
                    ));
                }
                let end = first
                    .saturating_sub(1)
                    .saturating_add(limit)
                    .min(lines.len());
                let shown = lines[first - 1..end].join("\n");
                let suffix = if end < lines.len() {
                    format!(
                        "\n\n[Показаны строки {}–{} из {}. Для продолжения вызови read_file с start_line={} и max_lines={} .]",
                        first,
                        end,
                        lines.len(),
                        end + 1,
                        MAX_READ_LINES
                    )
                } else {
                    format!("\n\n[Конец файла. Всего строк: {}.]", lines.len())
                };
                Ok(format!(
                    "Содержимое {} (строки {}–{} из {}):\n{}{}",
                    target.display(),
                    first,
                    end,
                    lines.len(),
                    shown,
                    suffix
                ))
            }
            Self::WriteFile { path, content } => {
                if content.len() as u64 > MAX_TEXT_BYTES {
                    bail!("Создание файлов больше 32 КиБ пока отключено.");
                }
                let target = checked_path(path)?;
                let parent = target
                    .parent()
                    .context("У файла не указана родительская папка")?;
                if !parent.is_dir() {
                    bail!("Родительская папка не существует: {}", parent.display());
                }
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&target)
                    .with_context(|| {
                        format!(
                            "Не удалось создать файл {} (возможно, он уже существует)",
                            target.display()
                        )
                    })?;
                file.write_all(content.as_bytes())?;
                file.sync_data()?;
                drop(file);
                if fs::read(&target)? != content.as_bytes() {
                    bail!("Запись не подтверждена при повторном чтении")
                }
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
                    format!(
                        "Не удалось переместить {} в {}",
                        source.display(),
                        destination.display()
                    )
                })?;
                Ok(format!(
                    "Перемещено:\n{}\n→ {}",
                    source.display(),
                    destination.display()
                ))
            }
            Self::DeletePath { path } => {
                let target = checked_path(path)?;
                if !target.exists() {
                    bail!("Путь не существует: {}", target.display());
                }
                reject_root(&target)?;
                if target.is_dir() {
                    fs::remove_dir(&target).with_context(|| {
                        format!(
                            "Не удалось удалить папку {}. Удалять непустые папки пока запрещено.",
                            target.display()
                        )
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

// Restrict verification to the same canonical roots as read_file. Bound both
// compressed input and XML expansion. Never run macros or follow external links.
fn verify_file(path: &Path, contains: &[String]) -> Result<String> {
    use std::io::Read;
    let file = fs::File::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() == 0 {
        bail!("Файл пуст или недоступен")
    }
    if contains.len() > 64 || contains.iter().any(|s| s.is_empty() || s.len() > 2048) {
        bail!("Нужно от 1 до 64 непустых фрагментов до 2048 байт или пустой массив")
    }
    let report = format!("Подтверждён файл {} ({} байт)", path.display(), meta.len());
    if contains.is_empty() {
        return Ok(format!("{report}. Содержимое не проверено."));
    }
    const LIMIT: u64 = 16 * 1024 * 1024;
    if meta.len() > LIMIT {
        bail!("{report}. Превышен лимит проверки содержимого 16 МиБ")
    }
    let mut body = String::new();
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    if matches!(ext.as_str(), "xlsx" | "docx" | "odt" | "ods") {
        let mut archive = zip::ZipArchive::new(file)?;
        if archive.len() > 4096 {
            bail!("Слишком много частей документа")
        }
        let mut remaining = LIMIT;
        for i in 0..archive.len() {
            let part = archive.by_index(i)?;
            let name = part.name();
            if matches!(
                name,
                "xl/sharedStrings.xml" | "word/document.xml" | "content.xml"
            ) || name.starts_with("xl/worksheets/sheet") && name.ends_with(".xml")
            {
                let mut xml = String::new();
                part.take(remaining + 1).read_to_string(&mut xml)?;
                remaining = remaining
                    .checked_sub(xml.len() as u64)
                    .context("Превышен лимит распаковки")?;
                // Compare visible text nodes only, never OOXML tags or attributes.
                for node in xml
                    .split('>')
                    .skip(1)
                    .filter_map(|s| s.split_once('<').map(|p| p.0))
                    .filter(|n| !n.is_empty())
                {
                    body.push_str(
                        &node
                            .replace("&lt;", "<")
                            .replace("&gt;", ">")
                            .replace("&quot;", "\"")
                            .replace("&apos;", "'")
                            .replace("&amp;", "&"),
                    );
                    body.push('\n');
                }
            }
        }
    } else {
        file.take(LIMIT + 1).read_to_string(&mut body)?;
    }
    for needle in contains {
        if !body.contains(needle) {
            bail!("{report}. Не найдено «{needle}»")
        }
    }
    Ok(format!(
        "{report}. Найдены все {} текстовых фрагментов. Структура и оформление не проверялись.",
        contains.len()
    ))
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
    } else if let Some(rest) = value
        .strip_prefix("~/")
        .or_else(|| value.strip_prefix("~\\"))
    {
        value = profile.join(rest).to_string_lossy().into_owned();
    }

    let path = PathBuf::from(value);
    if !path.is_absolute() {
        bail!(
            "Нужен абсолютный путь или один из плейсхолдеров {{DESKTOP}}, {{DOCUMENTS}}, {{DOWNLOADS}}, {{USERPROFILE}}"
        );
    }
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        bail!("Относительные переходы '..' в путях запрещены");
    }
    Ok(path)
}

fn allowed_roots() -> Result<Vec<PathBuf>> {
    let profile = env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .context("Не удалось определить USERPROFILE")?;
    let mut roots = vec![
        fs::canonicalize(&profile)
            .with_context(|| format!("Не найдена папка профиля {}", profile.display()))?,
    ];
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
    if !roots
        .iter()
        .any(|root| canonical_ancestor.starts_with(root))
    {
        bail!(
            "Доступ разрешён внутри профиля пользователя, папки приложения или настроенной рабочей папки ({}). Запрошено: {}",
            roots
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", "),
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
    fn normalizes_single_desktop_action_only() {
        for item in [
            r#"{"action":"desktop","command":{"op":"inspect","window_id":10}}"#,
            r#"{"action":"desktop_inspect","window_id":10}"#,
            r#"{"action":"inspect","window_id":10}>"#,
        ] {
            let call = parse_tool_call(&format!("<localpc_tool>{item}</localpc_tool>")).unwrap();
            assert!(matches!(
                call,
                Some(ToolCall::Desktop {
                    command: DesktopAction::Inspect {
                        window_id: Some(10)
                    },
                    ..
                })
            ));
        }
        for item in [
            r#"{"action":"inspect","shell":"x"}"#,
            r#"{"action":"desktop_js"}"#,
            r#"{"action":"inspect"}{}"#,
        ] {
            assert!(parse_tool_call(&format!("<localpc_tool>{item}</localpc_tool>")).is_err());
        }
    }

    #[test]
    fn verifies_saved_text_and_office_parts_instead_of_trusting_paths() -> Result<()> {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir)?;
        let path = dir.join("result.xlsx");
        assert!(verify_file(&path, &[]).is_err());
        let mut zip = zip::ZipWriter::new(fs::File::create_new(&path)?);
        zip.start_file(
            "xl/sharedStrings.xml",
            zip::write::SimpleFileOptions::default(),
        )?;
        zip.write_all("<sst><si><t>Товар &amp; цена</t></si></sst>".as_bytes())?;
        zip.start_file(
            "xl/worksheets/sheet1.xml",
            zip::write::SimpleFileOptions::default(),
        )?;
        zip.write_all(b"<worksheet><c><v>42</v></c></worksheet>")?;
        drop(zip.finish()?);
        assert!(verify_file(&path, &["Товар & цена".into(), "42".into()]).is_ok());
        assert!(verify_file(&path, &["worksheet".into()]).is_err());
        let path = dir.join("result.txt");
        fs::write(&path, "Test 123")?;
        assert!(verify_file(&path, &["Test 123".into()]).is_ok());
        assert!(verify_file(&path, &["missing".into()]).is_err());
        Ok(())
    }

    #[test]
    fn parses_only_a_single_tool_call() {
        let parsed = parse_tool_call(
            r#"<localpc_tool>{"action":"create_directory","path":"{DESKTOP}\\тестовая"}</localpc_tool>"#,
        )
        .unwrap();
        assert!(matches!(parsed, Some(ToolCall::CreateDirectory { .. })));
        assert!(
            parse_tool_call(
                r#"Начну с изучения структуры проекта.
<localpc_tool>{"action":"list_directory","path":"D:\\AI\\LocalPC-Agent"}</localpc_tool>
Сейчас продолжу."#
            )
            .unwrap()
            .is_some()
        );
        assert!(
            parse_tool_call("Обычный ответ без инструмента")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn read_file_supports_default_and_explicit_line_ranges() {
        let default: ToolCall =
            serde_json::from_str(r#"{"action":"read_file","path":"C:\\project\\main.rs"}"#)
                .unwrap();
        assert!(matches!(
            default,
            ToolCall::ReadFile {
                start_line: 1,
                max_lines: 120,
                ..
            }
        ));

        let ranged: ToolCall = serde_json::from_str(
            r#"{"action":"read_file","path":"C:\\project\\main.rs","start_line":181,"max_lines":200}"#
        ).unwrap();
        assert!(matches!(
            ranged,
            ToolCall::ReadFile {
                start_line: 181,
                max_lines: 200,
                ..
            }
        ));
    }

    #[test]
    fn accepts_preamble_but_rejects_unknown_actions() {
        assert!(parse_tool_call(
            r#"Сейчас создам <localpc_tool>{"action":"create_directory","path":"{DESKTOP}\\x"}</localpc_tool>"#
        )
        .unwrap()
        .is_some());
        assert!(
            parse_tool_call(
                r#"<localpc_tool>{"action":"execute_shell","command":"whoami"}</localpc_tool>"#
            )
            .is_err()
        );
    }
}
