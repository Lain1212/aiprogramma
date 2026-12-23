//! Клетка: команда с урезанными правами. Пишет только в открытые ей папки, потомки выйти не могут.
mod label;
#[cfg(windows)]
mod windows;

use anyhow::{Context, Result, bail, ensure};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Mutex, MutexGuard, Once, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

#[cfg(windows)]
use windows as system;
pub use system::Process;

const MANY: usize = 50_000;
const THREADS: usize = 4;

/// Папки, на которых сейчас стоят отметки клетки.
static OPEN: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static MARKED: AtomicBool = AtomicBool::new(false);
static HIDDEN: AtomicBool = AtomicBool::new(false);

/// Открытые папки. Пока жива, другая команда в клетку не войдёт.
pub struct Cage {
    open: MutexGuard<'static, Vec<PathBuf>>,
    token: system::Token,
}

fn journal() -> PathBuf {
    crate::paths::data().join("cage.json")
}

/// Временная папка команд в клетке.
pub fn temp() -> PathBuf {
    std::env::temp_dir().join("LocalPC-Agent")
}

/// Готовит клетку, из которой можно писать только в `folders`, временную папку и кэши программ.
pub fn enter(folders: &[PathBuf]) -> Result<Cage> {
    if let Some(drive) = system::unguarded() {
        bail!("подключён диск {drive}, на котором Windows не проверяет права");
    }
    let token = system::token(label::CAGE)?;
    let user = system::user()?;
    let folders = folders.iter().map(|folder| suitable(folder)).collect::<Result<Vec<_>>>()?;
    let mut open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
    hide()?;
    for own in [temp(), crate::paths::cage()] {
        std::fs::create_dir_all(&own)?;
        system::mark(&own, true, &user)?;
    }
    for folder in folders {
        let files = files(&folder, MANY).with_context(|| format!("в папке {} слишком много файлов", folder.display()))?;
        if !open.contains(&folder) {
            open.push(folder.clone());
            MARKED.store(true, Ordering::Release);
            remember(&open);
        }
        system::mark(&folder, true, &user).with_context(|| format!("Windows не дала открыть папку {}", folder.display()))?;
        each(&files, |file| drop(system::mark(file, true, &user)));
    }
    Ok(Cage { open, token })
}

impl Cage {
    pub fn start(&self, cmd: &Command) -> Result<(Process, [std::io::PipeReader; 2])> {
        Process::start(cmd, &variables(), &self.token)
    }
}

impl Drop for Cage {
    /// Программа с отметкой клетки и запущенная вручную работала бы с урезанными правами.
    fn drop(&mut self) {
        let Ok(user) = system::user() else { return };
        for folder in self.open.iter() {
            let programs: Vec<_> = files(folder, usize::MAX).unwrap_or_default().into_iter().filter(|file| program(file)).collect();
            each(&programs, |file| drop(system::mark(file, false, &user)));
        }
    }
}

fn program(file: &Path) -> bool {
    file.extension().is_some_and(|kind| ["exe", "com", "scr"].iter().any(|one| kind.eq_ignore_ascii_case(one)))
}

/// Снимает все отметки. Вызывается, когда помощник закончил.
pub fn close() {
    if !MARKED.swap(false, Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(|| {
        let mut open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
        clean(&open);
        open.clear();
        remember(&open);
    });
}

/// Убирает отметки, оставшиеся после сбоя или выключения.
pub fn recover() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        std::thread::spawn(|| {
            let open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
            let Ok(text) = std::fs::read_to_string(journal()) else { return };
            let mut left: Vec<PathBuf> = serde_json::from_str(&text).unwrap_or_default();
            left.retain(|folder| !open.contains(folder));
            clean(&left);
            remember(&open);
        });
    });
}

fn clean(folders: &[PathBuf]) {
    let Ok(user) = system::user() else { return };
    for folder in folders {
        each(&files(folder, usize::MAX).unwrap_or_default(), |file| drop(system::mark(file, false, &user)));
        let _ = system::mark(folder, false, &user);
    }
}

fn remember(open: &[PathBuf]) {
    let file = journal();
    if open.is_empty() {
        let _ = std::fs::remove_file(&file);
    } else if let Ok(text) = serde_json::to_vec(open) {
        let _ = std::fs::create_dir_all(crate::paths::data());
        let _ = crate::platform::write_atomic(&file, &text);
    }
}

/// Переписку и настройки приложения из клетки не видно. Папка закрывается первой: новые файлы в ней закрыты сразу.
fn hide() -> Result<()> {
    if HIDDEN.load(Ordering::Acquire) {
        return Ok(());
    }
    let data = crate::paths::data();
    std::fs::create_dir_all(&data)?;
    system::shut(&data).context("Windows не дала закрыть папку приложения")?;
    each(&files(&data, usize::MAX).unwrap_or_default(), |file| drop(system::shut(file)));
    HIDDEN.store(true, Ordering::Release);
    Ok(())
}

/// Проверяет, что папку можно открыть целиком и это не затронет лишнего.
fn suitable(folder: &Path) -> Result<PathBuf> {
    let real = folder.canonicalize().with_context(|| format!("нет папки {}", folder.display()))?;
    let text = real.to_string_lossy();
    ensure!(!text.starts_with(r"\\?\UNC"), "папка {} на другом компьютере", folder.display());
    let plain = PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text));
    let place = plain.display();
    let within = |base: &Path| base.canonicalize().is_ok_and(|base| real.starts_with(base));
    let shared = crate::paths::home().canonicalize().is_ok_and(|home| home.starts_with(&real));
    ensure!(!shared, "папка {place} слишком общая");
    let system = ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramData"].into_iter().filter_map(std::env::var_os);
    let closed = system.map(PathBuf::from).chain([crate::paths::root().to_owned()]).any(|base| within(&base));
    ensure!(!closed && plain.parent().is_some(), "папка {place} служебная");
    Ok(plain)
}

/// Всё, что лежит в папке, кроме ссылок, самого приложения и мест, откуда программы запускаются сами.
fn files(folder: &Path, most: usize) -> Option<Vec<PathBuf>> {
    let root = crate::paths::root().canonicalize().unwrap_or_default();
    let own = |path: &Path| path.file_name() == root.file_name() && path.canonicalize().is_ok_and(|path| path == root);
    let mut found = Vec::new();
    let mut dirs = vec![folder.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            let name = entry.file_name().to_string_lossy().to_lowercase();
            let starts = ["windowspowershell", "powershell"].contains(&name.as_str());
            if kind.is_symlink() || kind.is_dir() && (starts || own(&entry.path())) {
                continue;
            }
            if kind.is_dir() {
                dirs.push(entry.path());
            }
            found.push(entry.path());
        }
        if found.len() > most {
            return None;
        }
    }
    Some(found)
}

fn each(files: &[PathBuf], work: impl Fn(&Path) + Sync) {
    let work = &work;
    std::thread::scope(|scope| {
        for part in files.chunks(files.len().div_ceil(THREADS).max(1)) {
            scope.spawn(move || part.iter().for_each(|file| work(file)));
        }
    });
}

/// Свои кэши: общие лежат в профиле пользователя, а туда из клетки не записать.
fn variables() -> Vec<(OsString, OsString)> {
    let (cage, temp) = (crate::paths::cage(), temp());
    let caches = [
        ("npm_config_cache", "npm"),
        ("YARN_CACHE_FOLDER", "yarn"),
        ("PIP_CACHE_DIR", "pip"),
        ("UV_CACHE_DIR", "uv"),
        ("NUGET_PACKAGES", "nuget"),
        ("NUGET_HTTP_CACHE_PATH", "nuget-http"),
        ("NUGET_PLUGINS_CACHE_PATH", "nuget-plugins"),
        ("NUGET_SCRATCH", "nuget-scratch"),
        ("DOTNET_CLI_HOME", "dotnet"),
        ("CARGO_HOME", "cargo"),
        ("GOCACHE", "go-build"),
        ("GOPATH", "go"),
        ("GRADLE_USER_HOME", "gradle"),
    ];
    // Сервер сборки после команды не остаётся: клетка закрывается вместе с ней.
    let words = [("MSBUILDDISABLENODEREUSE", "1"), ("DOTNET_ADD_GLOBAL_TOOLS_TO_PATH", "false")];
    caches
        .into_iter()
        .map(|(name, sub)| (name.into(), cage.join(sub).into_os_string()))
        .chain(["TEMP", "TMP"].map(|name| (name.into(), temp.clone().into_os_string())))
        .chain(words.map(|(name, value)| (name.into(), value.into())))
        .collect()
}

/// Строка вывода, из которой видно, что команде не дали что-то сделать.
pub fn refusal(text: &str) -> Option<String> {
    let system = std::io::Error::from_raw_os_error(5).to_string();
    let system = system.split(" (").next().unwrap_or("").trim_end_matches('.').to_lowercase();
    let signs = [
        "access is denied",
        "is denied.",
        "permission denied",
        "eperm",
        "eacces",
        "unauthorizedaccess",
        "winerror 5]",
        "os error 5)",
        "0x80070005",
        "отказано в доступе",
        &system,
    ];
    let line = text.lines().find(|line| {
        let line = line.to_lowercase();
        signs.iter().any(|sign| sign.len() > 4 && line.contains(sign))
    })?;
    Some(crate::text::clip(line.trim(), 300))
}

/// Вне Windows клетки нет: команда идёт только с разрешения.
#[cfg(not(windows))]
mod system {
    use super::*;

    pub struct Token;
    pub struct Process;

    impl Process {
        pub fn start(_: &Command, _: &[(OsString, OsString)], _: &Token) -> Result<(Self, [std::io::PipeReader; 2])> {
            bail!("клетка есть только в Windows")
        }
        pub fn ended(&self) -> Result<Option<i32>> {
            Ok(Some(1))
        }
        pub fn kill(&self) {}
    }

    pub fn token(_: u32) -> Result<Token> {
        bail!("клетка есть только в Windows")
    }
    pub fn user() -> Result<Vec<u8>> {
        bail!("клетка есть только в Windows")
    }
    pub fn unguarded() -> Option<String> {
        None
    }
    pub fn mark(_: &Path, _: bool, _: &[u8]) -> std::io::Result<bool> {
        Ok(false)
    }
    pub fn shut(_: &Path) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(all(test, windows))]
mod tests;
