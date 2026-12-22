//! Вышла ли новая версия. Сравниваем свой EXE с тем, что лежит в последнем релизе.
//! Само ничего не скачивается и не запускается.
use anyhow::{Context, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

const RELEASE: &str = "https://api.github.com/repos/Lain1212/aiprogramma/releases/latest";
const FILE: &str = "LocalPC-Agent.exe";
/// Всегда последняя версия.
pub const LINK: &str =
    "https://github.com/Lain1212/aiprogramma/releases/latest/download/LocalPC-Agent.exe";

#[derive(Default)]
pub struct Check(Arc<AtomicBool>);

impl Check {
    /// Проверяет в фоне. Собранное не из main сравнивать с релизом бессмысленно.
    pub fn start(ctx: &egui::Context) -> Self {
        let check = Self::default();
        if !cfg!(test) && option_env!("GITHUB_REF_NAME") == Some("main") {
            let (found, ctx) = (check.0.clone(), ctx.clone());
            std::thread::spawn(move || {
                if matches!(newer(), Ok(true)) {
                    found.store(true, Ordering::Release);
                    ctx.request_repaint();
                }
            });
        }
        check
    }

    #[cfg(all(test, feature = "preview"))]
    pub fn found() -> Self {
        Self(Arc::new(AtomicBool::new(true)))
    }

    pub fn available(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

fn digest(release: &Value) -> Option<&str> {
    let assets = release["assets"].as_array()?;
    let file = assets.iter().find(|a| a["name"] == FILE)?;
    file["digest"].as_str()?.strip_prefix("sha256:")
}

fn newer() -> Result<bool> {
    let response = reqwest::blocking::Client::builder()
        .user_agent(concat!("LocalPC-Agent/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(15))
        .build()?
        .get(RELEASE)
        .send()?
        .error_for_status()?;
    let mut body = String::new();
    response.take(1024 * 1024).read_to_string(&mut body)?;
    let release: Value = serde_json::from_str(&body)?;
    let latest = digest(&release).context("В релизе нет приложения")?;
    let mine = Sha256::digest(std::fs::read(std::env::current_exe()?)?);
    Ok(!latest.eq_ignore_ascii_case(&format!("{mine:x}")))
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_the_digest_of_the_program() {
        let release = serde_json::json!({"assets":[
            {"name":"LocalPC-Agent-windows-x64.zip","digest":"sha256:aa"},
            {"name":"LocalPC-Agent.exe","digest":"sha256:bb"}]});
        assert_eq!(super::digest(&release), Some("bb"));
        assert_eq!(super::digest(&serde_json::json!({"message":"Not Found"})), None);
        assert!(super::LINK.ends_with(super::FILE));
    }
}
