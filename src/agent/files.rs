use super::Output;
use crate::{
    journal::{Change, Trail},
    platform::{self, write_atomic},
};
use anyhow::{Context, Result, bail, ensure};
use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1251};
use std::{
    borrow::Cow,
    fmt::Write,
    fs,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::SystemTime,
};

const MAX_FILE: u64 = 20 * 1024 * 1024;
const MAX_CHARS: usize = 12_000;

pub fn resolve(raw: &str, workspace: &Path) -> Result<PathBuf> {
    let mut text = raw.trim().trim_matches(['"', '\'']).to_owned();
    ensure!(!text.is_empty() && !text.contains('\0'), "Не указан путь");
    if text == "~" || text.starts_with("~/") || text.starts_with("~\\") {
        text.replace_range(..1, &crate::paths::home().to_string_lossy());
    }
    while let Some(start) = text.find('%') {
        let end = text[start + 1..].find('%').map(|i| start + 1 + i);
        let value = end.and_then(|end| std::env::var(&text[start + 1..end]).ok());
        match (end, value) {
            (Some(end), Some(value)) if !value.contains('%') => {
                text.replace_range(start..=end, &value)
            }
            _ => break,
        }
    }
    ensure!(
        !text.starts_with("\\\\") && !text.starts_with("//"),
        "Сетевые пути не поддерживаются"
    );
    if cfg!(windows) {
        ensure!(!text.chars().skip(2).any(|c| c == ':'), "Некорректный путь");
    }
    let full = std::path::absolute(workspace.join(&text))?;
    let mut clean = PathBuf::new();
    for part in full.components() {
        match part {
            Component::ParentDir => {
                clean.pop();
            }
            Component::CurDir => (),
            other => clean.push(other),
        }
    }
    Ok(clean)
}

const NEAR: usize = 12;

pub(super) fn absent(what: &str, path: &Path) -> String {
    let mut text = format!("{what} {}", path.display());
    let Some(folder) = path.ancestors().skip(1).find(|folder| folder.is_dir()) else { return text };
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let named = entries.filter_map(|entry| {
        let name = entry.file_name().to_string_lossy().into_owned();
        let end = if entry.file_type().is_ok_and(|kind| kind.is_dir()) { std::path::MAIN_SEPARATOR_STR } else { "" };
        (!name.starts_with('.') && name != "desktop.ini").then(|| name + end)
    });
    let mut names: Vec<_> = named.take(NEAR + 1).collect();
    names.sort();
    let _ = match names.len() {
        0 => write!(text, ". Папка {} пустая", folder.display()),
        1..=NEAR => write!(text, ". В папке {} есть: {}", folder.display(), names.join(", ")),
        _ => write!(text, ". Найти похожее имя в папке {} можно через list_files с find", folder.display()),
    };
    text
}

fn load(path: &Path) -> Result<Vec<u8>> {
    ensure!(path.try_exists().unwrap_or(true), absent("Нет файла", path));
    let meta = fs::metadata(path).with_context(|| format!("Нет доступа к {}", path.display()))?;
    ensure!(meta.is_file(), "{} — не файл. Для папок есть list_files", path.display());
    ensure!(meta.len() <= MAX_FILE, "Файл слишком большой: {} МБ", meta.len() / 1_048_576);
    fs::read(path).with_context(|| format!("Не удалось прочитать {}", path.display()))
}

fn decode(bytes: &[u8]) -> Result<(String, &'static Encoding, bool)> {
    if let Some((encoding, _)) = Encoding::for_bom(bytes) {
        return Ok((encoding.decode(bytes).0.into_owned(), encoding, true));
    }
    if let Ok(text) = std::str::from_utf8(bytes)
        && !text.contains('\0')
    {
        return Ok((text.to_owned(), UTF_8, false));
    }
    ensure!(!bytes.contains(&0), "Это не текстовый файл");
    let (text, _, bad) = WINDOWS_1251.decode(bytes);
    ensure!(!bad, "Не удалось определить кодировку файла");
    Ok((text.into_owned(), WINDOWS_1251, false))
}

fn encode(text: &str, encoding: &'static Encoding, bom: bool) -> Result<Vec<u8>> {
    if encoding == UTF_16LE || encoding == UTF_16BE {
        let little = encoding == UTF_16LE;
        let units = std::iter::once(0xFEFF).chain(text.encode_utf16());
        return Ok(units
            .flat_map(|u| if little { u.to_le_bytes() } else { u.to_be_bytes() })
            .collect());
    }
    if encoding == WINDOWS_1251 {
        let (bytes, _, lost) = encoding.encode(text);
        return Ok(if lost { text.as_bytes().to_vec() } else { bytes.into_owned() });
    }
    let mut out = if bom { b"\xEF\xBB\xBF".to_vec() } else { Vec::new() };
    out.extend(text.as_bytes());
    Ok(out)
}

pub fn is_image(path: &Path) -> bool {
    path.extension().is_some_and(|x| {
        ["png", "jpg", "jpeg"].iter().any(|e| x.eq_ignore_ascii_case(e))
    })
}

pub fn read(path: &Path, from: usize, count: usize) -> Result<Output> {
    let bytes = load(path)?;
    if is_image(path) {
        return Ok(Output {
            text: format!("Картинка {}", path.display()),
            image: Some(crate::images::shrink(&bytes)?),
            ..Output::default()
        });
    }
    let (text, ..) = decode(&bytes)?;
    let total = text.lines().count();
    let from = from.max(1);
    let mut body = String::new();
    let mut last = from - 1;
    for line in text.lines().skip(from - 1).take(count.clamp(1, 2000)) {
        if !body.is_empty() && body.len() + line.len() > MAX_CHARS * 2 {
            break;
        }
        body.push_str(&crate::text::clip(line, MAX_CHARS));
        body.push('\n');
        last += 1;
    }
    let mut out = format!("{} · строки {}–{} из {total}\n", path.display(), from.min(last), last);
    out.push_str(&body);
    if last < total {
        let _ = write!(out, "[дальше: from_line={}]", last + 1);
    }
    if let Some(command) = sums(path, &text).filter(|_| cfg!(windows)) {
        let _ = write!(
            out,
            "\n[Это таблица. В уме такие числа складываются с ошибкой, поэтому суммы, средние и количество считай командой: {command}]"
        );
    }
    Ok(Output::text(out))
}

fn sums(path: &Path, text: &str) -> Option<String> {
    const ROWS: usize = 6;
    let mut lines = text.lines().filter(|line| !line.trim().is_empty());
    let head = lines.next()?;
    let rows: Vec<_> = lines.take(20).collect();
    let even = |by: &char| {
        let count = |line: &str| line.matches(*by).count();
        count(head) > 0 && rows.iter().all(|row| count(row) == count(head))
    };
    let by = [';', '\t', ','].into_iter().find(even).filter(|_| rows.len() >= ROWS)?;
    let cells = |line: &str| line.split(by).map(|cell| cell.trim().trim_matches('"').to_owned()).collect::<Vec<_>>();
    let (names, rows): (_, Vec<_>) = (cells(head), rows.into_iter().map(cells).collect());
    let number = |cell: &str| cell.replace(',', ".").parse::<f64>().is_ok();
    let sum = (0..names.len()).rev().find(|i| !number(&names[*i]) && rows.iter().all(|row| number(&row[*i])))?;
    let name = |i: usize| format!("'{}'", crate::platform::quoted(&names[i]));
    let by = if by == '\t' { "\"`t\"".to_owned() } else { format!("'{by}'") };
    let mut command = format!("Import-Csv '{}' -Delimiter {by}", crate::platform::quoted(&path.to_string_lossy()));
    if let Some(filter) = (0..names.len()).find(|i| *i != sum) {
        command.push_str(&format!(" | Where-Object {} -like 'ЧТО_ОТОБРАТЬ*'", name(filter)));
    }
    let value = name(sum);
    let plain = rows.iter().all(|row| !row[sum].contains(','));
    command.push_str(&match plain {
        true => format!(" | Measure-Object {value} -Sum"),
        false => format!(" | ForEach-Object {{ [double]($_.{value} -replace ',','.') }} | Measure-Object -Sum"),
    });
    Some(command)
}

const LOST: &str = "\nПрежний файл слишком большой для запасной копии, вернуть его не выйдет. Скажи об этом пользователю";

fn put(path: &Path, bytes: &[u8], trail: &Trail) -> Result<bool> {
    trail.change(Change::Put(path, bytes), || {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("Не удалось создать {}", parent.display()))?;
        }
        write_atomic(path, bytes)
    })
}

fn marked<'a>(path: &Path, content: &'a str) -> Cow<'a, str> {
    let script = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ps1") || e.eq_ignore_ascii_case("psm1"));
    if script && !content.is_ascii() && !content.starts_with('\u{feff}') {
        return format!("\u{feff}{content}").into();
    }
    content.into()
}

pub fn write(path: &Path, content: &str, trail: &Trail) -> Result<Output> {
    ensure!(!path.is_dir(), "{} — это папка", path.display());
    let content = &*marked(path, content);
    let existed = path.exists();
    let safe = put(path, content.as_bytes(), trail)?;
    Ok(Output::done(format!(
        "{} {} · строк: {}{}",
        if existed { "Перезаписан" } else { "Создан" },
        path.display(),
        content.lines().count(),
        if safe { "" } else { LOST }
    )))
}

pub fn edit(path: &Path, old: &str, new: &str, all: bool, trail: &Trail) -> Result<Output> {
    let (text, encoding, bom) = decode(&load(path)?)?;
    ensure!(!old.is_empty(), "Пустой old_text. Для нового файла есть write_file");
    let windows = text.contains("\r\n");
    let fix = |s: &str| {
        let s = s.replace("\r\n", "\n");
        if windows { s.replace('\n', "\r\n") } else { s }
    };
    let (old, new) = (fix(old), fix(new));
    let found = text.matches(&old).count();
    if found == 0 {
        bail!("Такого текста в файле нет. Прочитай файл ещё раз и скопируй фрагмент точно")
    }
    ensure!(
        found == 1 || all,
        "Фрагмент встречается {found} раз. Добавь соседние строки или all=true"
    );
    ensure!(old != new, "Новый текст совпадает со старым");
    let safe = put(path, &encode(&text.replace(&old, &new), encoding, bom)?, trail)?;
    let note = if safe { "" } else { LOST };
    Ok(Output::done(format!("Изменён {} · замен: {found}{note}", path.display())))
}

fn size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} Б"),
        1024..1_048_576 => format!("{} КБ", bytes / 1024),
        1_048_576..1_073_741_824 => format!("{:.1} МБ", bytes as f64 / 1_048_576.),
        _ => format!("{:.1} ГБ", bytes as f64 / 1_073_741_824.),
    }
}

const SHELVES: [&str; 4] = ["appdata", "program files", "program files (x86)", "programdata"];

fn junk(path: &Path, name: &str) -> bool {
    const NAMES: [&str; 18] = [
        "$recycle.bin", ".cache", ".cargo", ".git", ".gradle", ".nuget", ".rustup", ".venv",
        ".vscode", "__pycache__", "appdata", "library", "node_modules", "program files",
        "program files (x86)", "programdata", "site-packages", "windows",
    ];
    NAMES.contains(&name.to_lowercase().as_str())
        || path == crate::paths::data()
        || path == crate::paths::browser()
}

pub fn touched(dir: &Path, since: SystemTime) -> bool {
    let fresh = |meta: &fs::Metadata| meta.modified().is_ok_and(|at| at >= since);
    let mut pending = vec![(dir.to_owned(), 0)];
    let mut left = 20_000;
    while let Some((dir, depth)) = pending.pop() {
        if fs::metadata(&dir).is_ok_and(|meta| fresh(&meta)) {
            return true;
        }
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten().take(left) {
            left -= 1;
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() && junk(&entry.path(), &entry.file_name().to_string_lossy()) {
                continue;
            }
            if meta.is_file() && fresh(&meta) {
                return true;
            }
            if meta.is_dir() && !crate::platform::is_link(&meta) && depth < 8 {
                pending.push((entry.path(), depth + 1));
            }
        }
    }
    false
}

fn lines_with(path: &Path, bytes: u64, text: &str) -> Option<String> {
    if bytes > 4 * 1024 * 1024 || is_image(path) {
        return None;
    }
    let (body, ..) = decode(&fs::read(path).ok()?).ok()?;
    let found: Vec<_> = body
        .lines()
        .enumerate()
        .filter(|(_, line)| line.to_lowercase().contains(text))
        .take(3)
        .map(|(i, line)| format!("\n  {}: {}", i + 1, crate::text::clip(line.trim(), 160)))
        .collect();
    (!found.is_empty()).then(|| found.concat())
}

fn fits(name: &str, find: &str) -> bool {
    let parts: Vec<&str> = find.split('*').collect();
    let [first, middle @ .., last] = &parts[..] else { return name.contains(find) };
    let Some(mut rest) = name.strip_prefix(first).and_then(|rest| rest.strip_suffix(last)) else { return false };
    middle.iter().all(|part| {
        let found = rest.find(part);
        rest = found.map_or("", |at| &rest[at + part.len()..]);
        found.is_some()
    })
}

fn masks(find: &str) -> Vec<&str> {
    let between: &[char] = if find.contains('*') { &['|', ';', ','] } else { &['|'] };
    find.split(between).map(str::trim).filter(|mask| !mask.is_empty()).collect()
}

pub fn list(path: &Path, find: &str, text: &str, cancel: &AtomicBool) -> Result<Output> {
    ensure!(path.is_dir(), absent("Нет папки", path));
    let find = find.trim().to_lowercase();
    let masks = masks(&find);
    let text = text.trim().to_lowercase();
    let deep = !find.is_empty() || !text.is_empty();
    let (mut rows, mut named) = (Vec::new(), Vec::new());
    let mut pending = vec![(path.to_owned(), 0)];
    let (mut seen, mut passed) = (0, Vec::new());
    while let Some((dir, depth)) = pending.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if depth == 0 => return Err(e).context("Нет доступа к папке"),
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            ensure!(!cancel.load(Ordering::Acquire), "Остановлено");
            seen += 1;
            let Ok(meta) = entry.path().symlink_metadata() else { continue };
            let name = entry.file_name().to_string_lossy().into_owned();
            if deep && meta.is_dir() && junk(&entry.path(), &name) {
                if SHELVES.contains(&name.to_lowercase().as_str()) && passed.len() < SHELVES.len() {
                    passed.push(entry.path().display().to_string());
                }
                continue;
            }
            let inside = match text.is_empty() {
                true => Some(String::new()),
                false if meta.is_file() => lines_with(&entry.path(), meta.len(), &text),
                false => None,
            };
            let shown = entry.path();
            let shown = shown.strip_prefix(path).unwrap_or(&shown).display().to_string();
            let row = |inside| (!meta.is_dir(), shown, meta.len(), inside);
            match inside {
                Some(inside) if find.is_empty() || masks.iter().any(|mask| fits(&name.to_lowercase(), mask)) => {
                    rows.push(row(inside))
                }
                None if find.is_empty() && name.to_lowercase().contains(&text) => named.push(row(String::new())),
                _ => (),
            }
            if deep && meta.is_dir() && !crate::platform::is_link(&meta) && depth < 8 {
                pending.push((entry.path(), depth + 1));
            }
        }
        let enough = if text.is_empty() { 1000 } else { 60 };
        if rows.len() >= enough || seen > 200_000 {
            break;
        }
    }
    let by_name = rows.is_empty() && !named.is_empty();
    if by_name {
        rows = named;
    }
    rows.sort();
    let mut out = format!("{} · найдено: {}\n", path.display(), rows.len());
    if by_name {
        let _ = writeln!(out, "Внутри файлов «{text}» нет, это совпадения в именах:");
    }
    if rows.is_empty() && !find.is_empty() && text.is_empty() {
        out.push_str("Файлов с таким именем нет. Слова внутри файлов ищет поле text.\n");
    }
    if !passed.is_empty() {
        let _ = writeln!(
            out,
            "Сюда поиск не заходил, а там лежат программы, их данные и логи: {}. Если нужно, поищи прямо там, указав папку в path.",
            passed.join(", ")
        );
    }
    for (i, (file, name, bytes, inside)) in rows.iter().enumerate() {
        if i == 300 || out.len() > MAX_CHARS {
            out.push_str("[список сокращён, уточни find]");
            break;
        }
        if *file {
            let _ = writeln!(out, "{name} · {}{inside}", size(*bytes));
        } else {
            let _ = writeln!(out, "{name}{}", std::path::MAIN_SEPARATOR);
        }
    }
    Ok(Output::text(out))
}

fn target(from: &Path, to: &Path) -> Result<PathBuf> {
    let new_folder = || !to.exists() && from.is_file() && from.extension().is_some() && to.extension().is_none();
    let inside = to.is_dir() || new_folder();
    Ok(if inside { to.join(from.file_name().context("Нет имени")?) } else { to.into() })
}

pub fn relocate(from: &Path, to: &Path, trail: &Trail) -> Result<Output> {
    ensure!(from.exists(), absent("Нет", from));
    let to = target(from, to)?;
    ensure!(!to.exists(), "{} уже существует", to.display());
    trail.change(Change::Move(from, &to), || {
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        platform::relocate(from, &to)
    })?;
    Ok(Output::done(format!("Перемещено в {}", to.display())))
}

fn removable(path: &Path) -> Result<()> {
    ensure!(path.symlink_metadata().is_ok(), absent("Нет", path));
    ensure!(path.parent().is_some_and(|p| p.parent().is_some()), "Корневые папки удалять нельзя");
    Ok(())
}

pub fn delete(path: &Path, trail: &Trail) -> Result<Output> {
    removable(path)?;
    trail.change(Change::Delete(path), || {
        trash::delete(path).map_err(|e| anyhow::anyhow!("Не удалось отправить в корзину: {e}"))
    })?;
    Ok(Output::done(format!("{} в корзине", path.display())))
}

pub fn erase(path: &Path, trail: &Trail) -> Result<Output> {
    removable(path)?;
    trail.change(Change::Erase(path), || {
        let gone = match path.symlink_metadata()?.is_dir() {
            true => fs::remove_dir_all(path),
            false => fs::remove_file(path).or_else(|e| fs::remove_dir(path).map_err(|_| e)),
        };
        gone.with_context(|| format!("Не всё удалось стереть в {}", path.display()))
    })?;
    Ok(Output::done(format!("{} стёрто мимо корзины, вернуть нельзя", path.display())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("Файлы {}", uuid::Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn paths_are_absolute_without_tricks() {
        let work = std::env::temp_dir();
        assert_eq!(resolve("a/../b.txt", &work).unwrap(), work.join("b.txt"));
        assert_eq!(resolve("\"b.txt\"", &work).unwrap(), work.join("b.txt"));
        assert!(resolve("~/x", &work).unwrap().starts_with(crate::paths::home()));
        for bad in ["", "\\\\server\\share", "//server/share", "\\\\.\\PhysicalDrive0"] {
            assert!(resolve(bad, &work).is_err(), "{bad}");
        }
        assert!(resolve("50% готово.txt", &work).unwrap().ends_with("50% готово.txt"));
    }

    #[test]
    fn a_table_comes_with_a_way_to_count_it() {
        let table = |rows: &str| sums(Path::new("a.csv"), &format!("дата;статья;сумма\n{rows}"));
        let rows = |sum: &str| (1..=8).map(|i| format!("2026-03-0{i};кафе;{i}{sum}\n")).collect::<String>();
        let found = table(&rows("0")).unwrap();
        assert_eq!(found, "Import-Csv 'a.csv' -Delimiter ';' | Where-Object 'дата' -like 'ЧТО_ОТОБРАТЬ*' | Measure-Object 'сумма' -Sum");
        assert!(table(&rows("0,50")).unwrap().ends_with("ForEach-Object { [double]($_.'сумма' -replace ',','.') } | Measure-Object -Sum"));
        assert_eq!(table(&rows(" руб.")), None);
        assert_eq!(table("2026-03-01;кафе;5"), None);
        assert_eq!(sums(Path::new("a.txt"), "Привет, это письмо.\nВ нём, как обычно, слова.\n"), None);
    }

    #[test]
    fn a_change_anywhere_in_a_folder_is_noticed() {
        let dir = std::env::temp_dir().join(format!("Перемены {}", uuid::Uuid::new_v4()));
        let deep = dir.join("src/глубже");
        fs::create_dir_all(&deep).unwrap();
        fs::create_dir_all(dir.join("node_modules")).unwrap();
        fs::write(deep.join("a.py"), "1").unwrap();
        let pause = || std::thread::sleep(std::time::Duration::from_millis(60));
        let since = || {
            pause();
            let now = SystemTime::now();
            pause();
            now
        };
        let now = since();
        assert!(!touched(&dir, now));
        fs::write(dir.join("node_modules/b.js"), "1").unwrap();
        assert!(!touched(&dir, now), "чужие библиотеки не в счёт");
        fs::write(deep.join("a.py"), "2").unwrap();
        assert!(touched(&dir, now));
        let now = since();
        fs::remove_file(deep.join("a.py")).unwrap();
        assert!(touched(&dir, now), "удаление тоже перемена");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_name_is_found_by_a_part_or_a_mask() {
        for (name, find) in [
            ("а.tmp", "*.tmp"), ("отчёт за май.docx", "май"), ("отчёт за май.docx", "отчёт*.docx"),
            ("отчёт за май.docx", "*за*"), ("a.tar.gz", "a*.*.gz"), ("a", "*"),
        ] {
            assert!(fits(name, find), "{name} {find}");
        }
        for (name, find) in [("tmp-заметки.txt", "*.tmp"), ("а.tmp.txt", "*.tmp"), ("май.txt", "отчёт*"), ("aa", "aa*a")] {
            assert!(!fits(name, find), "{name} {find}");
        }
    }

    #[test]
    fn a_wrong_name_is_answered_with_the_names_nearby() {
        let dir = dir();
        let wrong = dir.join("menu.txt");
        let said = |path: &Path| read(path, 1, 100).unwrap_err().to_string();
        assert!(said(&wrong).ends_with("пустая"), "{}", said(&wrong));
        fs::write(dir.join("меню.txt"), "1").unwrap();
        fs::write(dir.join("desktop.ini"), "1").unwrap();
        fs::create_dir(dir.join("Супы")).unwrap();
        let near = format!("есть: Супы{}, меню.txt", std::path::MAIN_SEPARATOR);
        assert!(said(&wrong).ends_with(&near), "{}", said(&wrong));
        assert!(said(&dir.join("Второе/a.txt")).ends_with(&near), "папки в пути тоже может не быть");
        let gone = delete(&wrong, &Trail::default()).unwrap_err().to_string();
        assert!(gone.starts_with("Нет ") && gone.ends_with(&near), "{gone}");
        for i in 0..NEAR {
            fs::write(dir.join(format!("{i}.txt")), "1").unwrap();
        }
        assert!(said(&wrong).contains("list_files с find") && !said(&wrong).contains("меню"), "{}", said(&wrong));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn edit_keeps_encoding_and_line_endings() {
        let dir = dir();
        let path = dir.join("старый.txt");
        fs::write(&path, WINDOWS_1251.encode("раз\r\nдва\r\nтри").0).unwrap();
        assert!(read(&path, 1, 100).unwrap().text.contains("два"));
        edit(&path, "раз\nдва", "раз\nДВА", false, &Trail::default()).unwrap();
        assert_eq!(fs::read(&path).unwrap(), WINDOWS_1251.encode("раз\r\nДВА\r\nтри").0.as_ref());
        let wide = encode("a\r\nb", UTF_16LE, true).unwrap();
        fs::write(&path, &wide).unwrap();
        edit(&path, "b", "я", false, &Trail::default()).unwrap();
        assert_eq!(fs::read(&path).unwrap(), encode("a\r\nя", UTF_16LE, true).unwrap());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn edit_needs_one_exact_place() {
        let dir = dir();
        let path = dir.join("a.rs");
        write(&path, "x = 1\nx = 1\n", &Trail::default()).unwrap();
        assert!(edit(&path, "x = 1", "x = 2", false, &Trail::default()).unwrap_err().to_string().contains("2 раз"));
        assert!(edit(&path, "y", "z", false, &Trail::default()).is_err());
        edit(&path, "x = 1", "x = 2", true, &Trail::default()).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "x = 2\nx = 2\n");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reading_is_paged_and_listing_searches_deep() {
        let dir = dir();
        let text: String = (1..=50).map(|i| format!("строка {i}\n")).collect();
        write(&dir.join("sub/deep/Notes.txt"), &text, &Trail::default()).unwrap();
        let page = read(&dir.join("sub/deep/Notes.txt"), 11, 10).unwrap().text;
        assert!(page.contains("строки 11–20 из 50") && page.contains("from_line=21"));
        assert!(!page.contains("строка 21"));
        let stop = AtomicBool::new(false);
        assert!(list(&dir, "", "", &stop).unwrap().text.contains("sub"));
        assert!(list(&dir, "*notes*", "", &stop).unwrap().text.contains("Notes.txt"));
        for (name, bytes) in [
            ("a.txt", "первая\nКорзина покупок".as_bytes().to_vec()),
            ("b.txt", WINDOWS_1251.encode("моя корзина").0.into_owned()),
            ("c.bin", vec![0, 1, 2]),
            ("node_modules/d.txt", "корзина".as_bytes().to_vec()),
        ] {
            let path = dir.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        let found = list(&dir, "", "корзина", &stop).unwrap().text;
        assert!(found.contains("2: Корзина покупок") && found.contains("1: моя корзина"), "{found}");
        assert!(found.contains("найдено: 2\n") && !found.contains("node_modules"), "{found}");
        assert!(list(&dir, "b.", "корзина", &stop).unwrap().text.contains("найдено: 1\n"));
        fs::write(dir.join("b.bin"), [0, 159, 146, 150]).unwrap();
        assert!(read(&dir.join("b.bin"), 1, 10).is_err());
        relocate(&dir.join("b.bin"), &dir.join("sub"), &Trail::default()).unwrap();
        assert!(dir.join("sub/b.bin").is_file());
        assert!(relocate(&dir.join("sub/b.bin"), &dir.join("sub/deep/Notes.txt"), &Trail::default()).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn files_go_into_a_folder_that_is_not_there_yet() {
        let dir = dir();
        for name in ["дача.jpg", "отпуск.jpg", "заметка"] {
            fs::write(dir.join(name), name).unwrap();
        }
        let go = |from: &str, to: &str| relocate(&dir.join(from), &dir.join(to), &Trail::default()).unwrap();
        go("дача.jpg", "Фото");
        go("отпуск.jpg", "Фото");
        assert!(dir.join("Фото/дача.jpg").is_file() && dir.join("Фото/отпуск.jpg").is_file());
        go("Фото/дача.jpg", "Фото/сад.jpg");
        go("заметка", "запись");
        go("Фото", "Альбом");
        assert!(dir.join("Альбом/сад.jpg").is_file() && dir.join("запись").is_file());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn several_kinds_of_files_are_found_at_once() {
        let dir = dir();
        for name in ["дача.JPG", "схема.png", "смета, май.pdf", "рецепт.txt"] {
            fs::write(dir.join(name), "1").unwrap();
        }
        let count = |find: &str| {
            let found = list(&dir, find, "", &AtomicBool::new(false)).unwrap().text;
            found.lines().skip(1).filter(|line| line.contains(" · ")).count()
        };
        for find in ["*.jpg|*.jpeg|*.png", "*.jpg, *.png", "*.jpg;*.png", "дача|схема"] {
            assert_eq!(count(find), 2, "{find}");
        }
        assert_eq!((count("смета, май"), count("*.gif|*.bmp")), (1, 0));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_search_says_where_it_did_not_go() {
        let dir = dir();
        let inner = dir.join("AppData/Roaming/Игра/logs");
        fs::create_dir_all(&inner).unwrap();
        fs::write(inner.join("client.log"), "ошибка").unwrap();
        let look = |at: &Path, find| list(at, find, "", &AtomicBool::new(false)).unwrap().text;
        let found = look(&dir, "*.log");
        let missed = dir.join("AppData").display().to_string();
        assert!(found.contains("найдено: 0\n") && found.contains(&missed) && found.contains("логи"), "{found}");
        assert!(look(&dir.join("AppData"), "*.log").contains("client.log"));
        assert!(!look(&dir, "").contains("не заходил"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_name_searched_as_text_is_still_found() {
        let dir = dir();
        fs::create_dir(dir.join("Проект")).unwrap();
        fs::write(dir.join("Проект/б.tmp"), "1").unwrap();
        let look = |text| list(&dir, "", text, &AtomicBool::new(false)).unwrap().text;
        let found = look("tmp");
        assert!(found.contains("найдено: 1\n") && found.contains("в именах") && found.contains("б.tmp"), "{found}");
        assert!(look("нигде").contains("найдено: 0\n"));
        let named = |find: &str| list(&dir, find, "", &AtomicBool::new(false)).unwrap().text;
        assert!(named("нигде").contains("ищет поле text"));
        fs::write(dir.join("а.txt"), "убрать все tmp").unwrap();
        let found = look("tmp");
        assert!(found.contains("а.txt") && !found.contains("б.tmp"), "{found}");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_script_keeps_russian_words() {
        let dir = dir();
        let saved = |name: &str, text: &str| {
            write(&dir.join(name), text, &Trail::default()).unwrap();
            fs::read(dir.join(name)).unwrap()
        };
        assert_eq!(saved("а.ps1", "echo 'Привет'"), "\u{feff}echo 'Привет'".as_bytes());
        assert_eq!(saved("б.PS1", "echo 1"), b"echo 1");
        assert_eq!(saved("в.txt", "Привет"), "Привет".as_bytes());
        assert!(!read(&dir.join("а.ps1"), 1, 10).unwrap().text.contains('\u{feff}'));
        fs::remove_dir_all(dir).unwrap();
    }
}
