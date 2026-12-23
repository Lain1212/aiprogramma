//! Решение по фактам: нужен ли вопрос, с какими правами выполнять и как рассказать об этом человеку.
use super::{
    facts::{Deed, ERASES, SECRET, SYSTEM},
    programs::{key, spoken},
    value::{ANY, BELOW, NAME, Place, Spot, WEB, holed, place},
};
use crate::agent::policy::{self, Places, Risk, inside, real};
use std::path::{Path, PathBuf};

const PLUGIN: &str = "Запускает код из плагина";
const SENDS: &str = "Отправляет данные в интернет";
const UNSEEN: &str = "Обращается к адресу, которого заранее не видно";

/// От безобидного к опасному.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Только смотрит, вопрос не нужен.
    #[default]
    Free,
    /// Всё понято и безобидно, как обычная запись файла.
    Known,
    /// Понятно не всё. Без вопроса — только с урезанными правами.
    Caged,
    /// С урезанными правами не заработает.
    Outside,
    /// Непонятно главное, спрашивать всегда.
    Hidden,
    /// Понятно и опасно, спрашивать всегда.
    Danger,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Closed {
    /// Переписка и настройки самого приложения.
    Own,
    /// Профиль браузера.
    Logins,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Opens {
    #[default]
    Nothing,
    Site,
    Window,
}

#[derive(Clone, Debug, Default)]
pub struct Verdict {
    pub level: Level,
    /// Почему нужен вопрос.
    pub why: &'static str,
    pub closed: Option<Closed>,
    /// Что команда сделает, если это видно целиком. Иначе пусто.
    pub story: String,
    /// Программы, которым можно поверить до конца задачи.
    pub programs: Vec<String>,
    /// Кроме этих программ, в команде всё понятно.
    pub clear: bool,
    /// Запускает программы, а не только команды самого PowerShell.
    pub runs: bool,
    pub alters: bool,
    pub opens: Opens,
    /// Куда можно писать с урезанными правами.
    pub folders: Vec<PathBuf>,
}

struct Scale<'a> {
    places: &'a Places,
    dir: &'a Path,
    all: Verdict,
    stories: Vec<(Level, String)>,
    /// Самое важное из того, о чём рассказать нечего.
    silent: Option<Level>,
    writes: Vec<PathBuf>,
    plugin: bool,
}

pub fn decide(deeds: &[Deed], dir: &Path, places: &Places) -> Verdict {
    let mut folders = vec![places.workspace.clone()];
    if places.write(dir) == Risk::Ask && !inside(&real(dir), &places.workspace) {
        folders.push(dir.to_owned());
    }
    let all = Verdict { clear: true, folders, ..Verdict::default() };
    let mut scale = Scale { places, dir, all, stories: Vec::new(), silent: None, writes: Vec::new(), plugin: false };
    scale.guard(dir);
    deeds.iter().for_each(|deed| scale.weigh(deed));
    scale.settle()
}

impl Scale<'_> {
    fn raise(&mut self, level: Level, why: &'static str) {
        if level > self.all.level {
            self.all.why = "";
            self.all.level = level;
        }
        if level == self.all.level && self.all.why.is_empty() {
            self.all.why = why;
        }
    }

    fn tell(&mut self, level: Level, why: &'static str, story: String) {
        self.raise(level, why);
        if !self.stories.iter().any(|(_, known)| *known == story) {
            self.stories.push((level, story));
        }
    }

    fn hush(&mut self, level: Level, why: &'static str) {
        self.raise(level, why);
        self.silent = self.silent.max(Some(level));
    }

    fn weigh(&mut self, deed: &Deed) {
        match deed {
            Deed::Look { place, content } => self.look(place, *content),
            Deed::Change(place, how) => self.change(place, how),
            Deed::Erase(place) => self.erase(place),
            Deed::Run { name, args, looks, dir } => {
                self.words(name, args, dir.as_deref());
                self.plugin |= dir.as_ref().is_some_and(|dir| plugin(dir));
                self.all.runs = true;
                let key = key(name, args);
                if !self.all.programs.contains(&key) {
                    self.all.programs.push(key);
                }
                if !looks {
                    self.tell(Level::Caged, "", format!("Запустит {}", spoken(name, args)));
                }
            }
            Deed::Open { what, args } => {
                self.words(what, args, None);
                self.all.opens = Opens::Window;
                self.tell(Level::Known, "", format!("Откроет {}", spoken(what, args)));
            }
            Deed::Site(url) => {
                if self.all.opens == Opens::Nothing {
                    self.all.opens = Opens::Site;
                }
                let story = format!("Откроет сайт {}", crate::web::site(url));
                match policy::visit(url) {
                    Risk::Danger(why) => self.tell(Level::Danger, why, story),
                    _ => self.tell(Level::Known, "", story),
                }
            }
            Deed::Fetch { url, sends } => self.fetch(url, *sends),
            Deed::Harm(why, what) => self.tell(Level::Danger, why, what.clone()),
            Deed::Outside(why) => self.raise(Level::Outside, why),
            Deed::Unclear(_) => {
                self.all.clear = false;
                self.hush(Level::Caged, "");
            }
            Deed::Hidden(why) => self.hush(Level::Hidden, why),
        }
    }

    /// Закрытые места: их не открывает даже разрешение.
    fn guard(&mut self, path: &Path) {
        if policy::profile(path) || policy::logins(path) {
            self.all.closed = Some(Closed::Logins);
        } else if self.all.closed.is_none() && policy::inner(path) {
            self.all.closed = Some(Closed::Own);
        }
    }

    fn look(&mut self, place: &Place, content: bool) {
        let verb = if content { "Прочитает" } else { "Посмотрит" };
        match place {
            Place::File(spot) => {
                self.guard(&spot.path);
                self.plugin |= content && plugin(&spot.path);
                let deep = content && (spot.mask == "*" || !spot.path.is_file());
                let [full, short] = [true, false].map(|full| format!("{verb} {}", self.shown(spot, full)));
                match self.places.read(&whole(spot)) {
                    Risk::Danger(why) => self.tell(Level::Danger, why, full),
                    _ if deep && policy::holds_secrets(&spot.path) => self.tell(Level::Danger, SECRET, full),
                    // Своя папка из клетки не видна.
                    _ if deep && inside(&real(crate::paths::root()), &spot.path) => self.hush(Level::Caged, ""),
                    Risk::Ask => self.tell(Level::Known, "", short),
                    Risk::Free => (),
                }
            }
            Place::Share(_) => self.tell(Level::Known, "", format!("{verb} файлы на другом компьютере")),
            Place::Registry(path) => {
                let path = path.to_lowercase();
                if path.contains(r"\sam") || path.contains(r"\security") {
                    self.tell(Level::Danger, SECRET, "Прочитает пароли Windows".into());
                }
            }
            Place::Other => self.tell(Level::Known, "", "Посмотрит переменные".into()),
            Place::Unknown => self.hush(if content { Level::Caged } else { Level::Known }, ""),
        }
    }

    fn change(&mut self, place: &Place, how: &str) {
        self.all.alters |= *place != Place::Other;
        let how = if how.is_empty() { None } else { Some(how) };
        match place {
            Place::File(spot) => {
                self.guard(&spot.path);
                self.writes.push(spot.path.clone());
                let risk = if self.temporary(&spot.path) { Risk::Ask } else { self.places.write(&whole(spot)) };
                match (risk, how) {
                    (Risk::Danger(why), how) => {
                        let story = format!("{} {}", how.unwrap_or("Изменит"), self.shown(spot, true));
                        self.tell(Level::Danger, why, story);
                    }
                    (_, Some(how)) => {
                        let story = format!("{how} {}", self.shown(spot, false));
                        self.tell(Level::Known, "", story);
                    }
                    _ => self.raise(Level::Known, ""),
                }
            }
            Place::Share(share) => {
                let story = format!(r"{} \\{share}", how.unwrap_or("Изменит"));
                self.tell(Level::Danger, "Меняет файлы на другом компьютере", story);
            }
            Place::Registry(path) => self.tell(Level::Danger, SYSTEM, format!("Изменит реестр Windows: {path}")),
            Place::Other | Place::Unknown => self.hush(Level::Caged, ""),
        }
    }

    fn erase(&mut self, place: &Place) {
        self.all.alters |= *place != Place::Other;
        match place {
            Place::File(spot) => {
                self.guard(&spot.path);
                self.writes.push(spot.path.clone());
                let path = &spot.path;
                let kind = match spot.mask.as_str() {
                    "" if path.is_dir() => "папку ",
                    "" if path.is_file() => "файл ",
                    "*" => "всё из папки ",
                    _ => "",
                };
                let what = if spot.mask == "*" { path.display().to_string() } else { self.shown(spot, true) };
                let gone = spot.mask.is_empty() && !path.exists();
                if gone || self.temporary(path) && !inside(&real(&std::env::temp_dir()), path) {
                    self.tell(Level::Known, "", format!("Удалит {kind}{what}"));
                } else {
                    self.tell(Level::Danger, ERASES, format!("Удалит {kind}{what} мимо корзины"));
                }
            }
            Place::Share(share) => self.tell(Level::Danger, ERASES, format!(r"Удалит \\{share}")),
            Place::Registry(path) => self.tell(Level::Danger, SYSTEM, format!("Удалит из реестра Windows {path}")),
            Place::Other => self.raise(Level::Known, ""),
            Place::Unknown => self.tell(Level::Danger, ERASES, "Удалит файлы, какие именно, заранее не видно".into()),
        }
    }

    fn fetch(&mut self, url: &str, sends: bool) {
        let url = if url.contains("://") { url.to_owned() } else { format!("http://{url}") };
        if url.contains([ANY, BELOW]) {
            return self.hush(Level::Hidden, UNSEEN);
        }
        let host = url.split("://").nth(1).and_then(|rest| rest.split(['/', '?', '#']).next()).unwrap_or("");
        if url.contains(WEB) || holed(host) {
            return self.hush(Level::Caged, "");
        }
        let url = url.replace(NAME, "x");
        let site = crate::web::site(&url);
        let own = reqwest::Url::parse(&url).is_ok_and(|url| matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")));
        match policy::visit(&url) {
            _ if sends => self.tell(Level::Hidden, SENDS, format!("Отправит данные на {site}")),
            Risk::Danger(why) if !own => self.tell(Level::Danger, why, format!("Обратится к {site}")),
            _ => self.tell(Level::Known, "", format!("Загрузит данные с {site}")),
        }
    }

    /// Пути, которые передают программе: что она с ними сделает, неизвестно.
    fn words(&mut self, name: &str, args: &[String], dir: Option<&Path>) {
        let dir = dir.unwrap_or(self.dir);
        for text in std::iter::once(name).chain(args.iter().map(String::as_str)) {
            for path in named(text, dir, true) {
                self.guard(&path);
                self.plugin |= plugin(&path);
                if let Risk::Danger(_) = self.places.read(&path) {
                    self.tell(Level::Danger, SECRET, format!("Даст программе прочитать {}", path.display()));
                }
            }
        }
    }

    fn temporary(&self, path: &Path) -> bool {
        let path = real(path);
        inside(&path, &std::env::temp_dir()) && !inside(&path, &self.places.workspace)
    }

    /// Путь для рассказа: внутри рабочей папки короткий.
    fn shown(&self, spot: &Spot, full: bool) -> String {
        let path = whole(spot);
        let short = path.strip_prefix(&self.places.workspace).ok().filter(|_| !full);
        let text = short.unwrap_or(&path).to_string_lossy();
        if text.is_empty() { "рабочую папку".into() } else { text.replace([NAME, BELOW, ANY, WEB], "…") }
    }

    fn settle(mut self) -> Verdict {
        if self.plugin && self.all.runs {
            self.tell(Level::Danger, PLUGIN, "Запустит код из папки плагинов".into());
        }
        let top = self.all.level;
        let floor = if top == Level::Outside { Level::Caged } else { top };
        if top > Level::Free && self.silent < Some(floor) {
            let told: Vec<_> = self.stories.iter().filter(|(level, _)| *level >= floor).map(|(_, story)| story).collect();
            self.all.story = joined(&told);
        }
        // Программа, которая только смотрит, рядом с чем-то ещё от него уже не отделена.
        if self.all.runs && self.all.level == Level::Known {
            self.raise(Level::Caged, "");
        }
        if self.all.level == Level::Caged {
            let open = |path: &PathBuf| {
                let path = real(path);
                self.all.folders.iter().any(|folder| inside(&path, folder)) || inside(&path, &std::env::temp_dir())
            };
            if !self.writes.iter().all(open) {
                self.raise(Level::Outside, "Меняет файлы за пределами рабочей папки");
            } else if self.all.opens != Opens::Nothing {
                self.raise(Level::Outside, "Открывает окно программы");
            } else if self.all.closed == Some(Closed::Own) {
                self.raise(Level::Outside, "Читает папку самого приложения");
            }
        }
        self.all
    }
}

fn plugin(path: &Path) -> bool {
    inside(&real(path), &crate::paths::plugins())
}

fn whole(spot: &Spot) -> PathBuf {
    if spot.mask.is_empty() { spot.path.clone() } else { spot.path.join(&spot.mask) }
}

fn joined(stories: &[&String]) -> String {
    let lower = |text: &str| {
        let mut chars = text.chars();
        chars.next().map(|first| first.to_lowercase().chain(chars).collect::<String>()).unwrap_or_default()
    };
    match stories {
        [] => String::new(),
        [one] => (*one).clone(),
        [one, two] => format!("{one} и {}", lower(two)),
        [one, two, rest @ ..] => format!("{one}, {} и ещё {}", lower(two), rest.len()),
    }
}

/// Все пути, которые можно разглядеть в произвольном тексте. С `bare` — и просто имена того, что лежит в `dir`.
pub fn named(text: &str, dir: &Path, bare: bool) -> Vec<PathBuf> {
    let text = expanded(text).replace("$HOME", "~").replace(r"\\", r"\");
    let quote = |c: char| "'\"`«»\n".contains(c);
    let edge = |c: char| c.is_whitespace() || quote(c) || "=(),;|&<>".contains(c);
    // Путь с пробелами: в кавычках целиком или от буквы диска до конца строки.
    let drives = text.match_indices([':']).filter_map(|(at, _)| {
        let letter = text[..at].chars().next_back().filter(char::is_ascii_alphabetic)?;
        let start = at - letter.len_utf8();
        let alone = !text[..start].ends_with(char::is_alphanumeric);
        let rest = &text[start..];
        (alone && rest[2..].starts_with(['\\', '/'])).then(|| rest.split(quote).next().unwrap_or(rest))
    });
    let mut found = Vec::new();
    for word in text.split(edge).chain(text.split(quote)).chain(drives) {
        let word = word.trim();
        let known = || bare && !word.is_empty() && !holed(word) && dir.join(word).exists();
        let path = word.contains(['\\', '/']) || word.starts_with('.') || known();
        if !path || word.contains("://") {
            continue;
        }
        if let Place::File(spot) = place(word, Some(dir), true)
            && !found.contains(&spot.path)
        {
            found.push(spot.path);
        }
    }
    found
}

/// Подставляет переменные вида %USERPROFILE%.
fn expanded(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('%') {
        out.push_str(before);
        match after.split_once('%').and_then(|(name, after)| Some((std::env::var(name).ok().filter(|_| !name.is_empty())?, after))) {
            Some((value, after)) => {
                out.push_str(&value);
                rest = after;
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_found_inside_any_text() {
        let dir = Path::new(if cfg!(windows) { r"C:\Work" } else { "/Work" });
        let has = |text: &str, path: &str| {
            let path = PathBuf::from(if cfg!(windows) { path.into() } else { path.replace('\\', "/") });
            named(text, dir, false).contains(&path)
        };
        assert!(has(r"open('C:\\Users\\a\\.ssh\\id_rsa')", r"C:\Users\a\.ssh\id_rsa"));
        assert!(has(r"--from=D:/a/b.txt", r"D:\a\b.txt"));
        assert!(has(r#"copy "D:\Мои файлы\b.txt" x"#, r"D:\Мои файлы\b.txt"));
        assert!(has(r"посмотри D:\Мои файлы\b.txt", r"D:\Мои файлы\b.txt"));
        assert!(named("npm install left-pad https://a.ru/b/c", dir, true).is_empty());
    }

    #[test]
    fn a_story_is_one_sentence() {
        let all: Vec<String> = ["Удалит а", "Удалит б", "Удалит в", "Удалит г"].map(String::from).into();
        let some = |count| joined(&all.iter().take(count).collect::<Vec<_>>());
        assert_eq!((some(0).as_str(), some(1).as_str()), ("", "Удалит а"));
        assert_eq!((some(2).as_str(), some(4).as_str()), ("Удалит а и удалит б", "Удалит а, удалит б и ещё 2"));
    }
}
