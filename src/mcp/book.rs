//! Что лежит на диске: `servers.json` с настройками и рядом список инструментов,
//! чтобы не запускать серверы ради него.
use super::{
    client::Era,
    config::{Config, clean, unfold},
};
use crate::platform::write_atomic;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

pub const FILE: &str = "servers.json";
const CACHE: &str = "server-tools.json";
const SERVERS: &str = "mcpServers";
const PLUGINS: &str = "plugins";

/// Что пользователь решил о сервере из плагина. Сами настройки остаются в плагине.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Grant {
    pub on: bool,
    pub trusted: bool,
    pub off: BTreeSet<String>,
    /// Какую именно команду он разрешил. Другую нужно разрешать заново.
    pub print: String,
}

/// Что сервер рассказал о себе в прошлый раз.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Known {
    pub era: Era,
    pub tools: Vec<Value>,
}

#[derive(Default)]
pub struct Book {
    pub own: BTreeMap<String, Config>,
    pub grants: BTreeMap<String, Grant>,
    /// Почему файл не читается. Пока это так, поверх него ничего не пишем.
    pub broken: Option<String>,
    rest: Map<String, Value>,
    place: PathBuf,
    seen: Option<SystemTime>,
}

impl Book {
    pub fn open(data: &Path) -> Self {
        let mut book = Self { place: data.join(FILE), ..Self::default() };
        book.reread();
        book
    }

    /// Файл можно править руками. `true`, если в нём что-то новое.
    pub fn reread(&mut self) -> bool {
        let seen = fs::metadata(&self.place).and_then(|meta| meta.modified()).ok();
        if seen == self.seen {
            return false;
        }
        self.seen = seen;
        self.broken = None;
        if let Err(e) = self.read() {
            self.broken = Some(format!("Файл {FILE} не читается. {e:#}"));
        }
        true
    }

    fn read(&mut self) -> Result<()> {
        let text = match fs::read_to_string(&self.place) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            text => text?,
        };
        let text = clean(&text);
        let whole: Value = if text.is_empty() {
            json!({})
        } else {
            serde_json::from_str(&text).map_err(|e| anyhow::anyhow!("Ошибка в строке {}", e.line()))?
        };
        let mut rest = whole.as_object().context("Он должен начинаться с фигурной скобки")?.clone();
        let grants = rest.remove(PLUGINS).map(serde_json::from_value).transpose();
        let mut own = BTreeMap::new();
        for (name, value) in unfold(Value::Object(rest.clone()))? {
            own.insert(name.clone(), Config::read(value).with_context(|| format!("Сервер {name}"))?);
        }
        if rest.remove(SERVERS).is_none() {
            // Целиком вставленный чужой кусок без mcpServers: дальше он будет храниться в общем виде.
            rest.clear();
        }
        self.grants = grants.context("Раздел plugins")?.unwrap_or_default();
        (self.own, self.rest) = (own, rest);
        Ok(())
    }

    /// Испорченный файл человек ещё может поправить, затирать его нельзя.
    pub fn whole(&self) -> Result<()> {
        ensure!(self.broken.is_none(), "{}", self.broken.as_deref().unwrap_or_default());
        Ok(())
    }

    pub fn save(&mut self) -> Result<()> {
        self.whole()?;
        let mut whole = self.rest.clone();
        let own: Map<_, _> = self.own.iter().map(|(name, config)| (name.clone(), config.write())).collect();
        whole.insert(SERVERS.into(), Value::Object(own));
        if !self.grants.is_empty() {
            whole.insert(PLUGINS.into(), json!(self.grants));
        }
        write_atomic(&self.place, &serde_json::to_vec_pretty(&whole)?)?;
        self.seen = fs::metadata(&self.place).and_then(|meta| meta.modified()).ok();
        Ok(())
    }

    pub fn recall(&self) -> BTreeMap<String, Known> {
        let bytes = fs::read(self.place.with_file_name(CACHE)).unwrap_or_default();
        serde_json::from_slice(&bytes).unwrap_or_default()
    }

    /// Неудача не страшна: список просто спросят у серверов ещё раз.
    pub fn remember(&self, known: &BTreeMap<String, Known>) {
        if let Ok(bytes) = serde_json::to_vec(known) {
            let _ = write_atomic(&self.place.with_file_name(CACHE), &bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_can_be_edited_by_hand_and_is_never_lost() {
        let dir = std::env::temp_dir().join(format!("Серверы {}", uuid::Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let mut book = Book::open(&dir);
        assert!(book.own.is_empty() && book.broken.is_none() && !book.reread());
        let text = "{\n  // мои\n  \"mcpServers\": {\"a\": {\"command\": \"npx\", \"timeout\": 5},},\n  \"theme\": 1\n}";
        fs::write(dir.join(FILE), text).unwrap();
        assert!(book.reread() && book.own["a"].command == "npx");
        book.own.get_mut("a").unwrap().on = false;
        book.grants.insert("p/b".into(), Grant { on: true, ..Grant::default() });
        book.save().unwrap();
        assert!(!book.reread(), "своя запись не считается чужой правкой");
        let again = Book::open(&dir);
        assert!(!again.own["a"].on && again.grants["p/b"].on);
        let saved = fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(saved.contains("\"theme\": 1") && saved.contains("\"timeout\": 5"));
        fs::write(dir.join(FILE), "{\"mcpServers\": {").unwrap();
        let mut book = Book::open(&dir);
        assert!(book.broken.as_ref().unwrap().contains("строке 1") && book.save().is_err());
        assert_eq!(fs::read_to_string(dir.join(FILE)).unwrap(), "{\"mcpServers\": {");
        fs::remove_dir_all(dir).unwrap();
    }
}
