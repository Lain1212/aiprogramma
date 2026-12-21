//! No network work in discovery. Downloads are explicitly requested by the user
//! and restricted to a pinned file for a known model, independent of chat tools.
use super::{DownloadSpec, QWEN3_VL, QWEN4, compatible, model_family};
use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

const CATALOGUE: [DownloadSpec; 2] = [
    DownloadSpec {
        model: "Qwen4-35B-A3B-Uncensored-AD-IQ2_XS-00001-of-00002.gguf",
        name: "mmproj-Qwen4-35B-A3B-F16.gguf",
        bytes: 899_283_104,
        url: "https://huggingface.co/AtomicChat/Qwen4-35B-A3B-Uncensored-GGUF/resolve/95e7771c7eddf10c46201b6f425bf03d353b175c/mmproj-Qwen4-35B-A3B-F16.gguf?download=true",
        sha256: "2cbab98319622627295d8bc182e79e504e5417c868633119fe1c0037561f1855",
        family: &QWEN4,
    },
    DownloadSpec {
        model: "Qwen3VL-2B-Instruct-Q4_K_M.gguf",
        name: "mmproj-Qwen3VL-2B-Instruct-Q8_0.gguf",
        bytes: 445_053_216,
        url: "https://huggingface.co/Qwen/Qwen3-VL-2B-Instruct-GGUF/resolve/52d6c8ffea26cc873ac5ad116f8631268d7eb503/mmproj-Qwen3VL-2B-Instruct-Q8_0.gguf?download=true",
        sha256: "f9a68fabba69c3b81e153367b2c7521030b0fa8bb0de400c9599c8e6725f9c82",
        family: &QWEN3_VL,
    },
];

/// Cheap enough for every egui frame. The worker checks the actual GGUF before GET.
pub fn download_spec(model: &Path) -> Option<DownloadSpec> {
    let (_, first) = model_family(model)?;
    let name = first.file_name()?.to_str()?;
    CATALOGUE
        .into_iter()
        .find(|s| s.model.eq_ignore_ascii_case(name))
}

pub fn vision_dir() -> Result<PathBuf> {
    Ok(std::env::current_exe()?.with_file_name("Vision"))
}

fn check_dir(dir: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(dir)?;
    ensure!(
        meta.is_dir() && meta.file_attributes() & 0x400 == 0,
        "Vision должна быть обычной папкой рядом с EXE, без перенаправления"
    );
    Ok(())
}

impl DownloadSpec {
    fn check_file(self, path: &Path) -> Result<()> {
        let meta = fs::symlink_metadata(path)?;
        ensure!(
            meta.is_file() && meta.file_attributes() & 0x400 == 0,
            "Вместо проектора обнаружена ссылка или папка"
        );
        ensure!(meta.len() == self.bytes, "Неверный размер проектора Vision");
        ensure!(
            compatible(path, self.family, true).context("Не удалось прочитать GGUF проектора")?,
            "Проектор несовместим с выбранной моделью"
        );
        Ok(())
    }

    fn verify(self, path: &Path, cancel: &AtomicBool, progress: &mut dyn FnMut(u64)) -> Result<()> {
        self.check_file(path)?;
        let mut file = File::options().read(true).share_mode(1).open(path)?;
        let mut digest = Sha256::new();
        let mut buf = vec![0; 256 * 1024];
        let mut done = 0;
        loop {
            check_cancel(cancel)?;
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            done += n as u64;
            ensure!(done <= self.bytes, "Проектор больше ожидаемого размера");
            digest.update(&buf[..n]);
            progress(done);
        }
        ensure!(
            done == self.bytes && format!("{:x}", digest.finalize()) == self.sha256,
            "Не совпала SHA-256 проектора {}",
            self.name
        );
        check_cancel(cancel)
    }
}

pub(super) fn candidate(model: &Path) -> Option<PathBuf> {
    let spec = download_spec(model)?;
    let dir = vision_dir().ok()?;
    check_dir(&dir).ok()?;
    let path = dir.join(spec.name);
    spec.check_file(&path).ok()?;
    Some(path)
}

/// Called when starting llama.cpp on its own thread, including after a restart.
pub(super) fn verify_managed(path: &Path) -> Result<()> {
    let dir = vision_dir()?;
    if path.parent() != Some(dir.as_path()) {
        return Ok(());
    }
    if let Some(spec) = CATALOGUE.into_iter().find(|s| {
        path.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(s.name))
    }) {
        check_dir(&dir)?;
        spec.verify(path, &AtomicBool::new(false), &mut |_| {})?;
    }
    Ok(())
}

fn check_cancel(cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Ordering::Acquire), "Загрузка Vision отменена");
    Ok(())
}

fn trusted(url: &reqwest::Url) -> bool {
    url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && url.host_str().is_some_and(|h| {
            h == "huggingface.co" || h.ends_with(".huggingface.co") || h.ends_with(".hf.co")
        })
}

async fn fetch(spec: DownloadSpec, consume: &mut dyn FnMut(&[u8]) -> Result<()>) -> Result<()> {
    let url = reqwest::Url::parse(spec.url)?;
    ensure!(trusted(&url), "Недопустимый источник проектора");
    let client = reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 6 || !trusted(attempt.url()) {
                attempt.error("Недопустимое перенаправление при скачивании Vision")
            } else {
                attempt.follow()
            }
        }))
        .user_agent(concat!("LocalPC-Agent/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .timeout(Duration::from_secs(3600))
        .build()?;
    // Redirects may contain temporary signed URLs. Never log them or cache them.
    let mut res = client
        .get(url)
        .send()
        .await
        .map_err(reqwest::Error::without_url)
        .context("Не удалось подключиться к Hugging Face")?;
    ensure!(
        res.status() == reqwest::StatusCode::OK,
        "Сервер загрузки Vision вернул HTTP {}",
        res.status()
    );
    if let Some(len) = res.content_length() {
        ensure!(
            len == spec.bytes,
            "Размер скачиваемого проектора не соответствует выбранной версии"
        );
    }
    while let Some(bytes) = res
        .chunk()
        .await
        .map_err(reqwest::Error::without_url)
        .context("Соединение прервано во время скачивания Vision")?
    {
        consume(&bytes)?;
    }
    Ok(())
}

fn retrieve(
    spec: DownloadSpec,
    cancel: &AtomicBool,
    consume: &mut dyn FnMut(&[u8]) -> Result<()>,
) -> Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            // Keep the same request between polls, but drop it promptly if cancelled
            // while waiting for DNS, redirects, headers or the next network chunk.
            let mut request = Box::pin(fetch(spec, consume));
            loop {
                check_cancel(cancel)?;
                if let Ok(result) =
                    tokio::time::timeout(Duration::from_millis(100), &mut request).await
                {
                    return result;
                }
            }
        })
}

// Only this operation's create_new temporary file is eligible for cleanup.
struct Partial(PathBuf);
impl Drop for Partial {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.0);
        }
    }
}

// Unlike fs::rename, MoveFileExW without REPLACE_EXISTING will not
// overwrite a competing writer. Both names are within the same directory.
fn publish(partial: &mut Partial, target: &Path) -> std::io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let from = wide(&partial.0);
    let to = wide(target);
    // SAFETY: NUL terminated buffers remain valid for the duration of this call.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    partial.0.clear();
    Ok(())
}

type Consumer<'a> = dyn FnMut(&[u8]) -> Result<()> + 'a;

fn install(
    dir: &Path,
    spec: DownloadSpec,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64),
    source: impl FnOnce(&mut Consumer<'_>) -> Result<()>,
) -> Result<PathBuf> {
    check_cancel(cancel)?;
    if !dir.try_exists()? {
        fs::create_dir(dir).with_context(|| {
            format!(
                "Нет доступа к {}. Поместите приложение в папку с правом записи.",
                dir.display()
            )
        })?;
    }
    check_dir(dir)?;
    let target = dir.join(spec.name);
    let existing = || {
        format!(
            "В Vision уже есть файл {}. Он оставлен без изменений.",
            spec.name
        )
    };
    if target.try_exists()? {
        spec.verify(&target, cancel, &mut progress)
            .with_context(existing)?;
        return Ok(target);
    }
    let tmp = dir.join(format!(".mmproj-{}.part", uuid::Uuid::new_v4()));
    let mut file = File::options()
        .create_new(true)
        .write(true)
        .share_mode(1)
        .open(&tmp)
        .context("Не удалось создать временный файл рядом с EXE")?;
    let mut partial = Partial(tmp);
    let mut bytes = 0u64;
    let mut reported = 0u64;
    let mut digest = Sha256::new();
    let result = source(&mut |chunk| {
        check_cancel(cancel)?;
        ensure!(
            chunk.len() as u64 <= spec.bytes - bytes,
            "Загрузка превысила ожидаемый размер проектора"
        );
        file.write_all(chunk)
            .context("Не удалось записать проектор в Vision. Проверьте свободное место.")?;
        bytes += chunk.len() as u64;
        digest.update(chunk);
        if bytes - reported >= 256 * 1024 || bytes == spec.bytes {
            progress(bytes);
            reported = bytes;
        }
        Ok(())
    });
    // Close the Windows file handle even when the network failed or cancelled.
    let result = result.and_then(|_| Ok(file.sync_all()?));
    drop(file);
    result?;
    check_cancel(cancel)?;
    ensure!(
        bytes == spec.bytes,
        "Неполный файл проектора, получено {bytes} из {} байт",
        spec.bytes
    );
    ensure!(
        format!("{:x}", digest.finalize()) == spec.sha256,
        "Не совпала SHA-256 загруженного проектора"
    );
    check_dir(dir)?;
    spec.check_file(&partial.0)?;
    check_cancel(cancel)?;
    match publish(&mut partial, &target) {
        Ok(()) => (),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            spec.verify(&target, cancel, &mut |_| {})
                .with_context(existing)?;
        }
        Err(e) => {
            return Err(e)
                .context("Не удалось сохранить проектор в папке Vision рядом с приложением");
        }
    }
    Ok(target)
}

pub fn download(model: &Path, cancel: &AtomicBool, progress: impl FnMut(u64)) -> Result<PathBuf> {
    download_to(&vision_dir()?, model, cancel, progress)
}

fn download_to(
    dir: &Path,
    model: &Path,
    cancel: &AtomicBool,
    progress: impl FnMut(u64),
) -> Result<PathBuf> {
    check_cancel(cancel)?;
    ensure!(
        model.is_absolute() && !model.components().any(|c| c == Component::ParentDir),
        "Укажите полный путь к GGUF"
    );
    let Some(spec) = download_spec(model) else {
        bail!("Нет проверенной загрузки для этой GGUF-модели")
    };
    let checked = crate::model::inspect(model.to_str().context("Некорректный путь к GGUF")?)?;
    ensure!(
        compatible(&checked.path, spec.family, false)?,
        "Содержимое GGUF не соответствует выбранному семейству модели"
    );
    install(dir, spec, cancel, progress, |consume| {
        retrieve(spec, cancel, consume)
    })
}

#[cfg(test)]
#[path = "download_tests.rs"]
mod tests;
