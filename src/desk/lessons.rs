//! Навыки: скачанные с плагинами и свои.
use super::Desk;
use crate::plugins::{self, Plugin, own::{self, Recipe}};
use anyhow::Result;
use std::slice;

impl Desk {
    /// Подключает навыки из плагинов, а перед ними свои.
    pub fn connect(&mut self, plugins: &[Plugin]) {
        self.own = own::open(&self.store.skills());
        let all: Vec<_> = std::iter::once(&self.own).chain(plugins).cloned().collect();
        self.skills = plugins::enabled(&all);
        self.before.clear();
    }

    fn reopen(&mut self) {
        let root = self.store.skills();
        self.own = own::open(&root);
        self.skills.retain(|skill| !skill.path.starts_with(&root));
        self.skills.splice(..0, plugins::enabled(slice::from_ref(&self.own)));
    }

    /// Помощник сохранил навык. Этот чат его уже знает, но список в начале разговора остаётся прежним:
    /// иначе модели пришлось бы перечитать весь разговор.
    pub(super) fn learned(&mut self) {
        let id = self.agent.chat_id.clone();
        self.before.entry(id).or_insert_with(|| self.skills.clone());
        self.reopen();
    }

    pub fn recipe(&self, name: &str) -> Result<Recipe> {
        own::recipe(&self.store.skills(), name)
    }

    pub fn correct_skill(&mut self, name: &str, recipe: &Recipe) -> Result<()> {
        self.changed(own::keep(&self.store.skills(), name, recipe))
    }

    pub fn switch_skill(&mut self, name: &str, on: bool) -> Result<()> {
        self.changed(own::switch(&self.store.skills(), name, on))
    }

    pub fn remove_skill(&mut self, name: &str) -> Result<()> {
        self.changed(own::remove(&self.store.skills(), name))
    }

    fn changed(&mut self, result: Result<()>) -> Result<()> {
        self.reopen();
        self.before.clear();
        result
    }
}
