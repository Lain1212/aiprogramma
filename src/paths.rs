use crate::platform::{self, Folder};
use anyhow::Result;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::OnceLock,
};

static ROOT: OnceLock<PathBuf> = OnceLock::new();

pub fn root() -> &'static Path {
    ROOT.get_or_init(|| {
        let beside = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_owned))
            .unwrap_or_else(|| PathBuf::from("."));
        if writable(&beside) {
            return beside;
        }
        local_app_data()
            .map(|p| p.join("LocalPC-Agent"))
            .filter(|p| writable(p))
            .unwrap_or(beside)
    })
}

pub fn home() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn desktop() -> PathBuf {
    folder(Folder::Desktop, "Desktop")
}

pub fn downloads() -> PathBuf {
    folder(Folder::Downloads, "Downloads")
}

/// Папку могли перенести на другой диск или в OneDrive, поэтому о ней спрашивают систему.
fn folder(folder: Folder, usual: &str) -> PathBuf {
    let found = platform::folder(folder).or_else(|| Some(home().join(usual)));
    found.filter(|path| path.is_dir()).unwrap_or_else(home)
}

fn local_app_data() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
}

fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".{}.probe", uuid::Uuid::new_v4()));
    let ok = fs::create_dir_all(dir).is_ok() && fs::write(&probe, b"").is_ok();
    let _ = fs::remove_file(probe);
    ok
}

pub fn data() -> PathBuf {
    root().join("Data")
}
pub fn models() -> PathBuf {
    root().join("Models")
}
pub fn runtime() -> PathBuf {
    root().join("Runtime")
}
pub fn plugins() -> PathBuf {
    root().join("Plugins")
}
pub fn browser() -> PathBuf {
    root().join("Browser")
}
/// Кэши программ, которые помощник запускает с урезанными правами.
pub fn cage() -> PathBuf {
    root().join("Cage")
}
pub fn log() -> PathBuf {
    data().join("llama-server.log")
}

fn old_data() -> Vec<PathBuf> {
    let mut dirs = vec![PathBuf::from(r"D:\AI\Projects\LocalPC-Agent\UserData")];
    dirs.extend(local_app_data().map(|p| p.join("LocalPC-Agent").join("UserData")));
    dirs
}

pub fn old_runtimes() -> Vec<PathBuf> {
    let mut dirs = vec![PathBuf::from(r"D:\AI\Программы\LocalPC-Agent\Runtime")];
    dirs.extend(local_app_data().map(|p| p.join("LocalPC-Agent").join("Runtime")));
    dirs.retain(|p| *p != runtime());
    dirs
}

pub fn migrate(data: &Path) -> Result<Option<PathBuf>> {
    migrate_from(&old_data(), data)
}

fn migrate_from(old: &[PathBuf], data: &Path) -> Result<Option<PathBuf>> {
    if data.join("settings.json").exists() || data.join("chats").exists() {
        return Ok(None);
    }
    let Some(from) = old.iter().find(|p| p.join("chats").is_dir() && **p != *data) else {
        return Ok(None);
    };
    let staging = data.with_extension("partial");
    if staging.exists() {
        fs::remove_dir_all(&staging)?;
    }
    fs::create_dir_all(staging.join("chats"))?;
    for entry in fs::read_dir(from.join("chats"))?.flatten() {
        if entry.path().extension().is_some_and(|x| x == "json") {
            fs::copy(entry.path(), staging.join("chats").join(entry.file_name()))?;
        }
    }
    for name in ["memory.md", "settings.json"] {
        if from.join(name).is_file() {
            fs::copy(from.join(name), staging.join(name))?;
        }
    }
    fs::create_dir_all(data)?;
    for entry in fs::read_dir(&staging)?.flatten() {
        fs::rename(entry.path(), data.join(entry.file_name()))?;
    }
    fs::remove_dir(&staging)?;
    Ok(Some(from.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_copies_once_and_keeps_the_original() -> Result<()> {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let old = dir.join("old");
        fs::create_dir_all(old.join("chats"))?;
        fs::write(old.join("chats/a.json"), b"{}")?;
        fs::write(old.join("memory.md"), "помни")?;
        let data = dir.join("app").join("Data");
        assert_eq!(migrate_from(&[dir.join("none"), old.clone()], &data)?, Some(old.clone()));
        assert_eq!(fs::read_to_string(data.join("memory.md"))?, "помни");
        assert!(data.join("chats/a.json").is_file() && old.join("chats/a.json").is_file());
        fs::write(data.join("memory.md"), "новое")?;
        assert_eq!(migrate_from(&[old], &data)?, None);
        assert_eq!(fs::read_to_string(data.join("memory.md"))?, "новое");
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
