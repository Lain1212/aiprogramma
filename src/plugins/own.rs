//! Навыки, которым помощника научил сам пользователь. Устроены как плагин, но лежат отдельно от скачанных.
use super::{FILES, Plugin, SHOWN, Skill, load, matter, scan, text};
use crate::platform::write_atomic;
use anyhow::{Context, Result, ensure};
use std::{fs, path::Path};

const ID: &str = "own";
pub const LONGEST: usize = SHOWN - 2_000;
pub const ABOUT: usize = 300;

/// То, что в навыке можно поправить.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recipe {
    /// Когда навык применять.
    pub about: String,
    pub text: String,
}

pub fn open(root: &Path) -> Plugin {
    let blank = || {
        let mut skills = scan(&root.join(FILES), ID);
        skills.iter_mut().for_each(|skill| skill.on = true);
        Plugin {
            id: String::new(),
            name: "Мои навыки".into(),
            about: String::new(),
            source: String::new(),
            version: String::new(),
            on: true,
            skills,
        }
    };
    Plugin { id: ID.into(), ..load(root).unwrap_or_else(blank) }
}

fn find(root: &Path, name: &str) -> Result<Skill> {
    let found = open(root).skills.into_iter().find(|skill| skill.name == name);
    found.with_context(|| format!("Навыка «{name}» уже нет"))
}

pub fn recipe(root: &Path, name: &str) -> Result<Recipe> {
    let text = text(&find(root, name)?.path)?;
    let head = matter::parse(&text);
    Ok(Recipe { about: matter::tidy(&head.about, ABOUT), text: head.body.trim().to_owned() })
}

/// Записывает новый навык или заменяет прежний с тем же именем.
pub fn keep(root: &Path, name: &str, recipe: &Recipe) -> Result<()> {
    ensure!(!recipe.text.trim().is_empty(), "В навыке пусто");
    ensure!(recipe.text.chars().count() <= LONGEST, "Слишком длинный навык. Уложитесь в {LONGEST} знаков");
    let mut own = open(root);
    let known = own.skills.iter().find(|skill| skill.name == name).map(|skill| skill.path.clone());
    let path = known.unwrap_or_else(|| root.join(FILES).join(name).join("SKILL.md"));
    fs::create_dir_all(path.parent().context("Нет папки навыка")?)?;
    let about = matter::tidy(&recipe.about, ABOUT).replace('\\', "\\\\").replace('"', "\\\"");
    let head = format!("---\nname: {name}\ndescription: \"{about}\"\nown: true\n---\n\n");
    write_atomic(&path, format!("{head}{}\n", recipe.text.trim()).as_bytes())?;
    if own.skills.iter().all(|skill| skill.name != name) {
        own.skills.push(Skill { name: name.to_owned(), about, path, on: true });
    }
    own.write(root)
}

pub fn switch(root: &Path, name: &str, on: bool) -> Result<()> {
    let mut own = open(root);
    own.skills.iter_mut().filter(|skill| skill.name == name).for_each(|skill| skill.on = on);
    own.write(root)
}

pub fn remove(root: &Path, name: &str) -> Result<()> {
    let skill = find(root, name)?;
    let dir = skill.path.parent().context("Нет папки навыка")?;
    trash::delete(dir).map_err(|e| anyhow::anyhow!("Не удалось отправить в корзину: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_own_skill_is_kept_corrected_and_removed() {
        let root = std::env::temp_dir().join(format!("Свои {}", uuid::Uuid::new_v4()));
        assert!(open(&root).skills.is_empty() && open(&root).on);
        let recipe = Recipe { about: "Просят \"отчёт\" из C:\\1С".into(), text: "1. Открой\n---\n2. Сохрани".into() };
        keep(&root, "отчёт", &recipe).unwrap();
        assert_eq!(super::recipe(&root, "отчёт").unwrap(), recipe);
        let skill = open(&root).skills.remove(0);
        assert!(skill.on && skill.about == recipe.about);
        let read = skill.read().unwrap();
        assert!(read.contains("2. Сохрани") && !read.contains("run_command, Read"), "{read}");

        switch(&root, "отчёт", false).unwrap();
        let next = Recipe { text: "Иначе".into(), ..recipe };
        keep(&root, "отчёт", &next).unwrap();
        keep(&root, "другой", &next).unwrap();
        let states: Vec<_> = open(&root).skills.into_iter().map(|skill| (skill.name, skill.on)).collect();
        assert_eq!(states, [("другой".into(), true), ("отчёт".into(), false)]);
        assert_eq!(super::recipe(&root, "отчёт").unwrap(), next);

        fs::remove_file(root.join("plugin.json")).unwrap();
        assert!(open(&root).skills.iter().all(|skill| skill.on), "без списка навыки не пропадают");
        assert!(keep(&root, "отчёт", &Recipe { text: "я".repeat(LONGEST + 1), ..Recipe::default() }).is_err());
        remove(&root, "отчёт").unwrap();
        assert!(super::recipe(&root, "отчёт").is_err() && open(&root).skills.len() == 1);
        fs::remove_dir_all(root).unwrap();
    }
}
