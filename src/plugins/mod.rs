mod catalog;
mod matter;
pub mod own;
mod servers;
mod source;

use crate::platform::write_atomic;
use anyhow::{Context, Result, ensure};
pub use catalog::{CATALOG, Offer};
pub use matter::{slug, tidy};
use serde::{Deserialize, Serialize};
pub use servers::servers;
pub use source::Order;
use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

const CARD: &str = "plugin.json";
const FILES: &str = "files";
const ABOUT: usize = 500;
const LONGEST: u64 = 1024 * 1024;
const SHOWN: usize = 12_000;
const NEARBY: usize = 40;
const NOTE: &str = "Инструкция написана для другого помощника. Его инструменты здесь называются так: \
    Bash — run_command, Read — read_file, Write — write_file, Edit — edit_file, Glob и Grep — list_files. \
    Относительные пути считай от папки навыка. Команды в Windows выполняет PowerShell. \
    Просьбы пользователя важнее навыка, разрешения приложения остаются в силе.";

const OWN: &str = "Ты записал его раньше по просьбе пользователя. Делай по нему, но новая просьба важнее. \
    Если что-то изменилось и шаг не сработал, сделай иначе и скажи об этом.";

#[derive(Clone, Debug, PartialEq)]
pub struct Skill {
    pub name: String,
    pub about: String,
    pub path: PathBuf,
    pub on: bool,
}

#[derive(Clone, Debug)]
pub struct Plugin {
    pub id: String,
    pub name: String,
    pub about: String,
    pub source: String,
    pub version: String,
    pub on: bool,
    pub skills: Vec<Skill>,
}

#[derive(Serialize, Deserialize)]
struct Card {
    name: String,
    about: String,
    source: String,
    version: String,
    on: bool,
    skills: Vec<String>,
}

pub fn installed(root: &Path) -> Vec<Plugin> {
    let mut found: Vec<_> = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|entry| load(&entry.path()))
        .collect();
    found.sort_by_key(|plugin| plugin.name.to_lowercase());
    found
}

fn load(dir: &Path) -> Option<Plugin> {
    let id = dir.file_name()?.to_str()?.to_owned();
    let card: Card = serde_json::from_slice(&fs::read(dir.join(CARD)).ok()?).ok()?;
    let mut skills = scan(&dir.join(FILES), &id);
    for skill in &mut skills {
        skill.on = card.skills.contains(&skill.name);
    }
    Some(Plugin {
        id,
        name: card.name,
        about: card.about,
        source: card.source,
        version: card.version,
        on: card.on,
        skills,
    })
}

pub fn enabled(plugins: &[Plugin]) -> Vec<Skill> {
    let mut found: Vec<Skill> = Vec::new();
    for plugin in plugins.iter().filter(|plugin| plugin.on) {
        for skill in plugin.skills.iter().filter(|skill| skill.on) {
            let mut skill = skill.clone();
            if found.iter().any(|other| other.name == skill.name) {
                skill.name = format!("{}:{}", plugin.id, skill.name);
            }
            found.push(skill);
        }
    }
    found
}

impl Plugin {
    pub fn save(&self, root: &Path) -> Result<()> {
        self.write(&root.join(&self.id))
    }

    fn write(&self, dir: &Path) -> Result<()> {
        let on = self.skills.iter().filter(|skill| skill.on);
        let card = Card {
            name: self.name.clone(),
            about: self.about.clone(),
            source: self.source.clone(),
            version: self.version.clone(),
            on: self.on,
            skills: on.map(|skill| skill.name.clone()).collect(),
        };
        write_atomic(&dir.join(CARD), &serde_json::to_vec_pretty(&card)?)
    }

    pub fn remove(&self, root: &Path) -> Result<()> {
        let dir = root.join(&self.id);
        ensure!(dir.join(CARD).is_file(), "Этот плагин уже удалён");
        trash::delete(&dir).map_err(|e| anyhow::anyhow!("Не удалось отправить в корзину: {e}"))
    }

    pub fn outdated(&self) -> bool {
        CATALOG.iter().any(|offer| offer.id == self.id && !offer.commit.starts_with(&self.version))
    }
}

impl Skill {
    pub fn read(&self) -> Result<String> {
        let text = text(&self.path)?;
        let head = matter::parse(&text);
        if head.own {
            let body = crate::text::clip(head.body.trim(), SHOWN);
            return Ok(format!("Навык {}. {OWN}\n\nИнструкция:\n{body}", self.name));
        }
        let body = head.body;
        let dir = self.path.parent().context("Нет папки навыка")?;
        let mut out = format!(
            "Навык {}. Если инструкция ниже сокращена, вызови use_skill ещё раз.\nПапка навыка: {}\n{NOTE}\n",
            self.name,
            dir.display()
        );
        if is_skill(&self.path) {
            out.push_str(&nearby(dir, &self.path));
        } else {
            out.push_str("$ARGUMENTS в тексте — это слова пользователя после названия навыка.\n");
        }
        out.push_str("\nИнструкция:\n");
        let Some((cut, _)) = body.char_indices().nth(SHOWN) else {
            out.push_str(body.trim());
            return Ok(out);
        };
        let shown = body[..cut].rfind('\n').map_or(cut, |at| at + 1);
        let before = text.len() - body.len() + shown;
        let line = text[..before].matches('\n').count() + 1;
        out.push_str(body[..shown].trim());
        out.push_str(&format!(
            "\n[Это не вся инструкция. Дальше: read_file, path={}, from_line={line}]",
            self.path.display()
        ));
        Ok(out)
    }
}

fn nearby(dir: &Path, own: &Path) -> String {
    let files: Vec<_> = walk(dir).into_iter().filter(|path| path != own).collect();
    if files.is_empty() {
        return String::new();
    }
    let mut out = String::from("Файлы навыка:\n");
    for path in files.iter().take(NEARBY) {
        out.push_str(&format!("- {}\n", path.strip_prefix(dir).unwrap_or(path).display()));
    }
    if files.len() > NEARBY {
        out.push_str(&format!("- …и ещё {}, их покажет list_files\n", files.len() - NEARBY));
    }
    out
}

fn text(path: &Path) -> Result<String> {
    let mut bytes = Vec::new();
    File::open(path)
        .with_context(|| format!("Нет файла навыка {}", path.display()))?
        .take(LONGEST)
        .read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_owned()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => pending.push(entry.path()),
                Ok(kind) if kind.is_file() => found.push(entry.path()),
                _ => (),
            }
        }
    }
    found.sort_by_cached_key(|path| (path.components().count(), path.clone()));
    found
}

fn is_skill(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name.eq_ignore_ascii_case("SKILL.md"))
}

fn is_command(path: &Path, top: &Path) -> bool {
    path.extension().is_some_and(|x| x.eq_ignore_ascii_case("md"))
        && path
            .ancestors()
            .skip(1)
            .take_while(|dir| *dir != top)
            .any(|dir| dir.file_name().is_some_and(|name| name == "commands"))
}

fn scan(files: &Path, id: &str) -> Vec<Skill> {
    let (skills, other): (Vec<_>, Vec<_>) = walk(files).into_iter().partition(|p| is_skill(p));
    let commands = other.into_iter().filter(|path| is_command(path, files));
    let skills = skills.into_iter().filter_map(|path| {
        let folder = path.parent().filter(|dir| *dir != files).and_then(Path::file_name);
        let own = folder.map_or(id.into(), |name| name.to_string_lossy().into_owned());
        describe(path, &own, false)
    });
    let commands = commands.filter_map(|path| {
        let own = path.file_stem()?.to_string_lossy().into_owned();
        describe(path, &own, true)
    });
    let mut found: Vec<Skill> = Vec::new();
    for skill in skills.chain(commands) {
        if found.iter().all(|other| other.name != skill.name) {
            found.push(skill);
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

fn describe(path: PathBuf, own: &str, command: bool) -> Option<Skill> {
    let text = text(&path).ok()?;
    let head = matter::parse(&text);
    if command && head.about.is_empty() {
        return None;
    }
    let given = if command { "" } else { head.name.as_str() };
    let name = [given, own].into_iter().map(matter::slug).find(|name| !name.is_empty())?;
    let about =
        if head.about.is_empty() { matter::paragraph(head.body) } else { head.about.clone() };
    Some(Skill { name, about: matter::tidy(&about, ABOUT), path, on: false })
}

#[cfg(test)]
mod tests;
