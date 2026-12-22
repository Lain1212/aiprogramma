//! Обновление одной кнопкой. Новый EXE скачивается из последнего релиза на GitHub,
//! сверяется с контрольной суммой и встаёт на место старого, после чего приложение
//! перезапускается. Чаты, модели и движок лежат в своих папках и не трогаются.
use crate::{
    download::{self, Asset},
    paths,
    runtime::Outbox,
};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex, atomic::AtomicBool},
    thread,
    time::Duration,
};

const RELEASE: &str = "https://api.github.com/repos/Lain1212/aiprogramma/releases/latest";
const FILES: &str = "https://github.com/Lain1212/aiprogramma/releases/download/";
const FILE: &str = "LocalPC-Agent.exe";
pub const PAGE: &str = "https://github.com/Lain1212/aiprogramma/releases/latest";
/// С этим словом новая версия запускается сразу после замены старой.
const UPDATED: &str = "--updated";

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub bytes: u64,
    url: String,
    sha256: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Unknown,
    Checking,
    Latest,
    Found(Release),
    Failed(String),
}

#[derive(Clone, Default)]
pub struct Check(Arc<Mutex<State>>);

impl Check {
    /// При запуске проверяет сама. Собранное не из main сравнивать с релизом
    /// имеет смысл только по просьбе.
    pub fn at_start(ctx: &egui::Context) -> Self {
        let check = Self::default();
        if !cfg!(test) && option_env!("GITHUB_REF_NAME") == Some("main") {
            check.run(ctx);
        }
        check
    }

    pub fn run(&self, ctx: &egui::Context) {
        self.set(State::Checking);
        let (check, ctx) = (self.clone(), ctx.clone());
        thread::spawn(move || {
            check.set(match newer() {
                Ok(Some(release)) => State::Found(release),
                Ok(None) => State::Latest,
                Err(e) => State::Failed(format!("Не получилось проверить: {e:#}")),
            });
            ctx.request_repaint();
        });
    }

    fn set(&self, state: State) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = state;
    }

    pub fn state(&self) -> State {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    #[cfg(all(test, feature = "preview"))]
    pub fn found() -> Self {
        let release = Release {
            version: "0.3.0".into(),
            bytes: 14_200_000,
            url: String::new(),
            sha256: String::new(),
        };
        Self(Arc::new(Mutex::new(State::Found(release))))
    }
}

/// Приложение из последнего релиза, если его описание полное и ведёт на GitHub.
fn latest(release: &Value) -> Option<Release> {
    let assets = release["assets"].as_array()?;
    let file = assets.iter().find(|a| a["name"] == FILE)?;
    let url = file["browser_download_url"].as_str().filter(|u| u.starts_with(FILES))?;
    let sha256 = file["digest"].as_str()?.strip_prefix("sha256:")?;
    let valid = sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_hexdigit());
    valid.then_some(())?;
    Some(Release {
        version: release["tag_name"].as_str()?.trim_start_matches('v').replace("-build.", ", сборка "),
        bytes: file["size"].as_u64()?,
        url: url.to_owned(),
        sha256: sha256.to_ascii_lowercase(),
    })
}

fn newer() -> Result<Option<Release>> {
    let response = reqwest::blocking::Client::builder()
        .user_agent(concat!("LocalPC-Agent/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(15))
        .build()?
        .get(RELEASE)
        .send()
        .context("нет связи с GitHub")?
        .error_for_status()
        .context("GitHub не ответил")?;
    let mut body = String::new();
    response.take(1024 * 1024).read_to_string(&mut body)?;
    let release = latest(&serde_json::from_str(&body)?).context("в релизе нет приложения")?;
    let mine = Sha256::digest(fs::read(std::env::current_exe()?)?);
    Ok((release.sha256 != format!("{mine:x}")).then_some(release))
}

fn dir() -> PathBuf {
    paths::data().join("Update")
}

fn previous() -> PathBuf {
    dir().join("previous.exe")
}

/// Скачивает новую версию и проверяет её. Рабочий EXE пока не трогает.
pub fn download(release: &Release, out: &Outbox, stop: &AtomicBool) -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    ensure!(
        exe.parent() == Some(paths::root()),
        "Папка с приложением защищена от записи. Скачайте новую версию со страницы на GitHub."
    );
    // Имя зависит от содержимого: недокачанное от прошлого релиза сюда не попадёт.
    let name = format!("{}.exe", release.sha256);
    for old in fs::read_dir(dir()).into_iter().flatten().flatten() {
        if !old.file_name().to_string_lossy().starts_with(&release.sha256) {
            let _ = fs::remove_file(old.path());
        }
    }
    let asset =
        Asset { name: &name, url: &release.url, bytes: release.bytes, sha256: &release.sha256 };
    download::fetch(&asset, &dir(), stop, |n| {
        out.progress(
            format!("{} из {} МБ", n / 1_000_000, release.bytes / 1_000_000),
            Some(n as f32 / release.bytes as f32),
        )
    })
}

/// Меняет работающий EXE на новый и запускает его. Текущую копию нужно закрыть.
pub fn apply(new: &Path) -> Result<()> {
    let exe = std::env::current_exe()?;
    let old = previous();
    replace(&exe, new, &old)?;
    if let Err(e) = Command::new(&exe).arg(UPDATED).spawn() {
        fs::rename(&exe, new).and_then(|()| fs::rename(&old, &exe))?;
        return Err(e).context("Новая версия не запустилась, осталась прежняя");
    }
    Ok(())
}

/// Работающий EXE нельзя удалить или перезаписать, но можно переименовать.
fn replace(exe: &Path, new: &Path, old: &Path) -> Result<()> {
    if old.exists() {
        fs::remove_file(old).context("Прошлое обновление ещё не закончилось")?;
    }
    fs::rename(exe, old).context("Windows не дала заменить приложение")?;
    if let Err(e) = fs::rename(new, exe) {
        fs::rename(old, exe)?;
        return Err(e).context("Windows не дала заменить приложение");
    }
    Ok(())
}

/// Убирает прошлую версию. Сразу после обновления она ещё закрывается, и новая
/// ждёт её: иначе обе держали бы в памяти по модели.
pub fn finish() {
    let patient = std::env::args().any(|a| a == UPDATED);
    clean(&previous(), if patient { 100 } else { 1 });
}

fn clean(old: &Path, tries: usize) {
    for _ in 0..tries {
        if !old.exists() || fs::remove_file(old).is_ok() {
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_complete_release_from_github_is_used() {
        let sha = "AB".repeat(32);
        let release = |url: &str, digest: &str| {
            json!({"tag_name":"v0.2.0-build.7","assets":[
                {"name":"LocalPC-Agent-windows-x64.zip","digest":"sha256:aa"},
                {"name":FILE,"digest":digest,"size":5,"browser_download_url":url}]})
        };
        let (url, digest) = (format!("{FILES}v1/{FILE}"), format!("sha256:{sha}"));
        let found = latest(&release(&url, &digest)).unwrap();
        assert_eq!((found.version.as_str(), found.bytes), ("0.2.0, сборка 7", 5));
        assert_eq!((&found.url, found.sha256), (&url, sha.to_lowercase()));
        assert!(latest(&release("https://example.com/a.exe", &digest)).is_none());
        assert!(latest(&release(&url, "sha256:../../a")).is_none());
        assert!(latest(&release(&url, "md5:1")).is_none());
        assert!(latest(&json!({"message":"Not Found"})).is_none());
    }

    #[test]
    fn a_failed_swap_brings_the_program_back() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        let (exe, new, old) = (dir.join("a.exe"), dir.join("n.exe"), dir.join("o.exe"));
        fs::write(&exe, "1").unwrap();
        assert!(replace(&exe, &new, &old).is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"1");
        fs::write(&new, "2").unwrap();
        fs::write(&old, "0").unwrap();
        replace(&exe, &new, &old).unwrap();
        assert_eq!((fs::read(&exe).unwrap(), fs::read(&old).unwrap()), (b"2".into(), b"1".into()));
        clean(&old, 1);
        assert!(!old.exists() && !new.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    /// Настоящий релиз скачивается, проверяется и встаёт на место этой программы.
    /// Она работает и при этом заменяется, поэтому запускать нужно её копию.
    #[cfg(windows)]
    #[test]
    #[ignore = "Downloads the latest release and replaces this executable"]
    fn live_update_replaces_the_running_program() {
        let release = newer().unwrap().expect("тесты не могут совпасть с релизом");
        println!("{release:?}");
        let (out, events) = Outbox::new(|| ());
        let new = download(&release, &out, &AtomicBool::new(false)).unwrap();
        println!("сообщений о ходе загрузки: {}", events.try_iter().count());
        let exe = std::env::current_exe().unwrap();
        replace(&exe, &new, &previous()).unwrap();
        let now = Sha256::digest(fs::read(&exe).unwrap());
        assert_eq!(format!("{now:x}"), release.sha256);
        assert!(previous().exists() && !new.exists());
    }

    #[test]
    #[ignore = "Играет роль работающей программы в следующей проверке"]
    fn stays_open() {
        thread::sleep(Duration::from_secs(60));
    }

    /// Программа заменяется, пока работает, а прошлая удаляется, когда закроется.
    #[cfg(windows)]
    #[test]
    fn a_running_program_can_be_replaced() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        let (exe, new, old) = (dir.join("a.exe"), dir.join("n.exe"), dir.join("o.exe"));
        fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        fs::write(&new, "2").unwrap();
        let mut running =
            Command::new(&exe).args(["stays_open", "--ignored"]).spawn().unwrap();
        thread::sleep(Duration::from_millis(300));
        replace(&exe, &new, &old).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"2");
        assert!(running.try_wait().unwrap().is_none());
        clean(&old, 2);
        assert!(old.exists());
        let waiting = thread::spawn({
            let old = old.clone();
            move || clean(&old, 100)
        });
        thread::sleep(Duration::from_millis(300));
        running.kill().unwrap();
        running.wait().unwrap();
        waiting.join().unwrap();
        assert!(!old.exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
