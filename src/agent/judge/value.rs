//! Значения внутри команды. Неизвестный кусок строки заменён знаком-пропуском.
use std::path::{Path, PathBuf};

/// Число или имя без косой черты.
pub const NAME: char = '\u{1}';
/// Путь вглубь папки, без выхода наверх.
pub const BELOW: char = '\u{2}';
/// Что угодно.
pub const ANY: char = '\u{3}';
/// Что угодно, полученное из интернета.
pub const WEB: char = '\u{4}';
/// Блок кода, который уже разобран.
pub const CODE: char = '\u{5}';

const MANY: usize = 64;

/// Все возможные строки. Для списка это его части, для ветвления варианты.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Value {
    pub items: Vec<String>,
    pub list: bool,
}

impl Value {
    pub fn one(text: impl Into<String>) -> Self {
        Self { items: vec![text.into()], list: false }
    }

    pub fn hole(hole: char) -> Self {
        Self::one(hole)
    }

    pub fn list(items: Vec<String>) -> Self {
        Self { items, list: true }.short()
    }

    fn short(mut self) -> Self {
        if self.items.len() > MANY {
            self.items = vec![self.unknown().into()];
        }
        self
    }

    /// Пропуск для результата, о котором известно только, из чего он сделан.
    pub fn unknown(&self) -> char {
        if self.has(WEB) { WEB } else { ANY }
    }

    pub fn has(&self, hole: char) -> bool {
        self.items.iter().any(|item| item.contains(hole))
    }

    /// Единственная строка без пропусков.
    pub fn known(&self) -> Option<&str> {
        match self.items.as_slice() {
            [item] if !holed(item) => Some(item),
            _ => None,
        }
    }

    pub fn all_known(&self) -> bool {
        !self.items.is_empty() && !self.items.iter().any(|item| holed(item))
    }

    pub fn add(&mut self, other: Self) {
        self.list |= other.list || !self.items.is_empty() && !other.items.is_empty();
        self.items.extend(other.items);
        *self = std::mem::take(self).short();
    }

    /// Варианты из двух веток.
    pub fn or(mut self, other: &Self) -> Self {
        self.items.extend(other.items.iter().filter(|item| !self.items.contains(item)).cloned().collect::<Vec<_>>());
        self.list |= other.list;
        self.short()
    }

    pub fn map(&self, f: impl Fn(&str) -> String) -> Self {
        Self { items: self.items.iter().map(|item| f(item)).collect(), list: self.list }
    }

    /// Все сочетания двух значений.
    pub fn with(&self, other: &Self, f: impl Fn(&str, &str) -> String) -> Self {
        // Пустое значение в строке — пустое место.
        let empty = [String::new()];
        let side = |value: &'_ Self| if value.items.is_empty() { empty.to_vec() } else { value.items.clone() };
        let (left, right) = (side(self), side(other));
        let all = left.iter().flat_map(|a| right.iter().map(|b| f(a, b)).collect::<Vec<_>>());
        let all = Self { items: all.collect(), list: self.list || other.list };
        if all.items.len() > MANY {
            let hole = if self.has(WEB) { WEB } else { other.unknown() };
            return Self { items: vec![hole.into()], list: all.list };
        }
        all
    }
}

pub fn holed(text: &str) -> bool {
    text.contains([NAME, BELOW, ANY, WEB, CODE])
}

/// Имя без косой черты и двоеточия: такой кусок не уведёт путь в другую папку.
pub fn leaf(text: &str) -> bool {
    !text.contains(['\\', '/', ':', BELOW, ANY, WEB]) && text != ".."
}

#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub path: PathBuf,
    /// Маска или пусто. С маской речь о том, что лежит внутри папки `path`.
    pub mask: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    File(Spot),
    Share(String),
    Registry(String),
    /// Переменные, сертификаты и прочее, что PowerShell показывает как папки.
    Other,
    Unknown,
}

/// Куда ведёт путь, если считать от папки `dir`. `literal` — звёздочки и скобки обычные знаки.
pub fn place(text: &str, dir: Option<&Path>, literal: bool) -> Place {
    let text = text.trim().replace('/', "\\");
    if let Some((provider, rest)) = text.split_once("::") {
        let provider = provider.rsplit('\\').next().unwrap_or("").to_lowercase();
        return match provider.as_str() {
            "filesystem" => place(rest, dir, literal),
            "registry" => Place::Registry(rest.to_owned()),
            "environment" | "variable" | "function" | "alias" | "certificate" => Place::Other,
            _ => Place::Unknown,
        };
    }
    let (text, exact) = match text.strip_prefix(r"\\?\") {
        Some(rest) => (rest, true),
        None => (text.as_str(), literal),
    };
    if text.is_empty() || text.starts_with(r"\\.\") {
        return Place::Unknown;
    }
    if let Some(share) = text.strip_prefix(r"\\").or_else(|| text.strip_prefix(r"UNC\")) {
        return Place::Share(share.to_owned());
    }
    let own = dir.map(|dir| dir.to_string_lossy().replace('/', "\\"));
    let own = own.as_deref().map(|own| own.strip_prefix(r"\\?\").unwrap_or(own));
    let (base, rest) = match text.split_once(':') {
        Some((drive, rest)) if leaf(drive) && !holed(drive) => {
            match (drive.to_lowercase().as_str(), drive.len()) {
                ("hklm" | "hkcu" | "hkcr" | "hku" | "hkcc", _) => return Place::Registry(text.to_owned()),
                ("env" | "variable" | "function" | "alias" | "cert" | "wsman", _) => return Place::Other,
                (_, 1) if rest.starts_with('\\') => (format!("{drive}:"), rest),
                (_, 1) if rest.is_empty() && own.is_some_and(|own| same(own, drive)) => (own.unwrap_or("").to_owned(), rest),
                _ => return Place::Unknown,
            }
        }
        _ => {
            let Some(own) = own else { return Place::Unknown };
            if text == "~" || text.starts_with("~\\") {
                (crate::paths::home().to_string_lossy().into_owned(), &text[1..])
            } else if text.starts_with('\\') {
                (own.split_once('\\').map_or(own, |(drive, _)| drive).to_owned(), text)
            } else {
                (own.to_owned(), text)
            }
        }
    };
    walk(&base, rest, exact)
}

fn same(own: &str, drive: &str) -> bool {
    own.get(..drive.len()).is_some_and(|own| own.eq_ignore_ascii_case(drive))
}

fn walk(base: &str, rest: &str, literal: bool) -> Place {
    let mut parts: Vec<&str> = base.split('\\').collect();
    while parts.last() == Some(&"") && parts.len() > 1 {
        parts.pop();
    }
    let mut words = rest.split('\\').peekable();
    while let Some(word) = words.next() {
        let open = !literal && word.contains(['*', '?', '[', '`']);
        if open || holed(word) {
            let mut left = vec![word];
            left.extend(words);
            if left.iter().any(|word| word.contains([ANY, WEB]) || word.trim_end() == "..") {
                return Place::Unknown;
            }
            let mask = if left.iter().any(|word| holed(word)) { "*".into() } else { left.join("\\") };
            return Place::File(Spot { path: whole(&parts), mask });
        }
        match word.trim_end_matches(' ') {
            "" | "." => (),
            ".." => {
                if parts.len() > 1 {
                    parts.pop();
                }
            }
            // Windows не различает имена с точкой на конце, а после двоеточия идёт имя потока внутри файла.
            name => parts.push(name.split(':').next().unwrap_or(name).trim_end_matches(['.', ' '])),
        }
    }
    Place::File(Spot { path: whole(&parts), mask: String::new() })
}

fn whole(parts: &[&str]) -> PathBuf {
    let text = parts.join("\\");
    let text = if parts.len() == 1 { text + "\\" } else { text };
    PathBuf::from(if cfg!(windows) { text } else { text.replace('\\', "/") })
}

impl Spot {
    /// Тот же путь строкой, чтобы команда могла передать его дальше.
    pub fn text(&self) -> String {
        let path = self.path.to_string_lossy();
        if self.mask.is_empty() { path.into_owned() } else { below(&path, &self.mask) }
    }
}

pub fn below(folder: &str, name: &str) -> String {
    format!("{}\\{}", folder.trim_end_matches(['\\', '/']), name.trim_start_matches(['\\', '/']))
}

/// Папка, в которой лежит путь.
pub fn parent(text: &str) -> String {
    match text.trim_end_matches(['\\', '/']).rsplit_once(['\\', '/']) {
        // Пропуск мог стоять за любую глубину, выше его папки это не поднимется.
        Some((up, last)) if last.contains(BELOW) => below(up, &BELOW.to_string()),
        Some((up, last)) if !holed(last) || leaf(last) => up.to_owned(),
        _ => ANY.into(),
    }
}

/// Последнее имя пути.
pub fn last(text: &str) -> String {
    let name = text.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or("");
    match () {
        () if name.contains([ANY, WEB]) => ANY.into(),
        () if name.contains(BELOW) => NAME.into(),
        () => name.to_owned(),
    }
}

/// Замена в строке, если точно видно, что она не заденет известную часть пути.
pub fn replaced(text: &str, what: &str, with: &str) -> String {
    let unknown = || if text.contains(WEB) { WEB.into() } else { ANY.into() };
    let plain = what.trim_end_matches('$').replace("\\.", ".");
    let simple = !plain.is_empty() && plain.chars().all(|c| c.is_alphanumeric() || " _-.".contains(c));
    if !simple || holed(what) || !leaf(with) || with.contains("..") || text.contains([ANY, WEB]) {
        return unknown();
    }
    let known = text.to_lowercase().contains(&plain.to_lowercase());
    match (holed(text), known) {
        (_, false) => text.to_owned(),
        (true, true) => unknown(),
        (false, true) => text.replace(&plain, with),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> String {
        match place(text, Some(Path::new(r"C:\Work\a")), false) {
            Place::File(spot) => format!("{}|{}", spot.path.to_string_lossy().replace('/', "\\"), spot.mask),
            other => format!("{other:?}"),
        }
    }

    #[test]
    fn a_path_is_understood_as_a_path() {
        for (text, want) in [
            ("b.txt", r"C:\Work\a\b.txt|"),
            (r"..\..\Windows/x", r"C:\Windows\x|"),
            (r".\*.txt", r"C:\Work\a|*.txt"),
            (r"D:\", r"D:\|"),
            (r"D:\x\..\..\..", r"D:\|"),
            (r"\Temp", r"C:\Temp|"),
            (r"C:\Windows. \System32.", r"C:\Windows\System32|"),
            (r"C:\a.txt:поток", r"C:\a.txt|"),
            (r"\\?\C:\a", r"C:\a|"),
            (r"FileSystem::C:\a", r"C:\a|"),
            ("C:", r"C:\Work\a|"),
            ("D:", "Unknown"),
            ("D:x", "Unknown"),
            (r"\\сервер\папка", "Share(\"сервер\\\\папка\")"),
            (r"\\.\PhysicalDrive0", "Unknown"),
            ("Env:PATH", "Other"),
            ("", "Unknown"),
        ] {
            assert_eq!(at(text), want, "{text}");
        }
        assert!(matches!(place(r"HKCU:\Software", None, false), Place::Registry(_)));
        assert_eq!(place("b.txt", None, false), Place::Unknown);
    }

    #[test]
    fn an_unknown_piece_cannot_hide_a_way_out() {
        assert_eq!(at(&format!(r"D:\фото\{NAME}.jpg")), r"D:\фото|*");
        assert_eq!(at(&format!(r"D:\фото\{BELOW}")), r"D:\фото|*");
        for bad in [format!(r"D:\фото\{ANY}"), format!("{ANY}.txt"), format!(r"D:\{NAME}\..\..\x"), WEB.into()] {
            assert_eq!(at(&bad), "Unknown", "{bad:?}");
        }
    }

    #[test]
    fn pieces_of_a_path_keep_what_is_known() {
        let file = format!(r"D:\a\{BELOW}");
        assert_eq!((parent(&file), last(&file)), (file.clone(), NAME.into()));
        assert_eq!((parent(r"D:\a\b.txt").as_str(), last(r"D:\a\b.txt").as_str()), (r"D:\a", "b.txt"));
        assert_eq!(replaced(r"D:\a\b.txt", r"\.txt$", ".md"), r"D:\a\b.md");
        assert_eq!(replaced(&file, ".txt", ".md"), file);
        assert_eq!(replaced(&file, "a", "b"), ANY.to_string());
        assert_eq!(replaced(&file, ".txt", r"\..\x"), ANY.to_string());
        let two = Value::list(vec!["a".into(), "b".into()]);
        assert_eq!(two.with(&Value::one("1"), |a, b| format!("{a}{b}")).items, ["a1", "b1"]);
        assert_eq!(Value::list(vec!["x".into(); 100]).items, [ANY.to_string()]);
    }
}
