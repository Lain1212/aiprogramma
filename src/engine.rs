//! Поиск и установка llama.cpp. Всё ставится в папку Runtime рядом с приложением.
use crate::{
    download::{self, Asset},
    paths,
    runtime::Outbox,
};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

/// Проверенная сборка. Флаги запуска сверены с документацией этой версии.
pub const VERSION: &str = "b13418";

const CPU: &[Asset] = &[Asset {
    name: "llama-b13418-bin-win-cpu-x64.zip",
    url: "https://github.com/ggml-org/llama.cpp/releases/download/b13418/llama-b13418-bin-win-cpu-x64.zip",
    bytes: 27_602_208,
    sha256: "04e64b1c07fb7ef70a332fcb6ed44accbc444ef56600b3b4046cfdbf870d36b9",
}];
const CUDA: &[Asset] = &[
    Asset {
        name: "llama-b13418-bin-win-cuda-12.4-x64.zip",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b13418/llama-b13418-bin-win-cuda-12.4-x64.zip",
        bytes: 390_178_095,
        sha256: "cf3b381c1ecfa6bbbc8b77b981eb7c2086aec6a9a7db4ed8962a9ec1e2be0e1b",
    },
    Asset {
        name: "cudart-llama-bin-win-cuda-12.4-x64.zip",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b13418/cudart-llama-bin-win-cuda-12.4-x64.zip",
        bytes: 391_443_627,
        sha256: "8c79a9b226de4b3cacfd1f83d24f962d0773be79f1e7b75c6af4ded7e32ae1d6",
    },
];

const SERVER: &str = if cfg!(windows) { "llama-server.exe" } else { "llama-server" };

fn is_program(path: &Path, min: u64) -> bool {
    let Ok(mut f) = File::open(path) else {
        return false;
    };
    if !f.metadata().is_ok_and(|m| m.is_file() && m.len() >= min) {
        return false;
    }
    let mut magic = [0; 2];
    !cfg!(windows) || (f.read_exact(&mut magic).is_ok() && magic == *b"MZ")
}

/// Маленький загрузчик llama-server.exe бесполезен без своей DLL.
pub fn valid(path: &Path) -> bool {
    path.file_name().is_some_and(|x| x.eq_ignore_ascii_case(SERVER))
        && is_program(path, 4096)
        && (!cfg!(windows)
            || is_program(&path.with_file_name("llama-server-impl.dll"), 1024 * 1024)
            || is_program(path, 2 * 1024 * 1024))
}

pub fn has_cuda(exe: &Path) -> bool {
    exe.with_file_name("ggml-cuda.dll").is_file()
}

fn find_in(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = pending.pop() {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                let partial = entry.file_name().to_string_lossy().starts_with(".partial-");
                if depth < 5 && !path.is_symlink() && !partial {
                    pending.push((path, depth + 1));
                }
            } else if valid(&path) {
                found.push(path);
            }
        }
    }
    // Проверенная версия раньше прочих.
    found.sort_by_key(|p| !p.to_string_lossy().contains(VERSION));
    found
}

/// Возвращает рабочий сервер. При первом запуске скачивает его сам.
pub fn prepare(configured: &str, gpu: bool, out: &Outbox, stop: &AtomicBool) -> Result<PathBuf> {
    let chosen = Path::new(configured.trim().trim_matches('"'));
    if valid(chosen) {
        return Ok(std::path::absolute(chosen)?);
    }
    let runtime = paths::runtime();
    let suits = |p: &PathBuf| p.to_string_lossy().contains(VERSION) && (!gpu || has_cuda(p));
    let installed = find_in(&runtime);
    if let Some(exe) = installed.iter().find(|p| suits(p)) {
        return Ok(exe.clone());
    }
    for old in paths::old_runtimes() {
        if let Some(exe) = find_in(&old).into_iter().find(|p| suits(p)) {
            out.progress("Переношу движок в папку приложения", None);
            if let Ok(exe) = adopt(&exe, &runtime, gpu) {
                return Ok(exe);
            }
        }
    }
    let mut result = download(&runtime, gpu, out, stop);
    if result.is_err() && gpu && !stop.load(Ordering::Acquire) {
        // Без CUDA медленнее, но работать можно. При следующем запуске попробуем снова.
        result = match installed.first() {
            Some(exe) => Ok(exe.clone()),
            None => download(&runtime, false, out, stop),
        };
    }
    result.or_else(|e| installed.first().cloned().ok_or(e))
}

fn folder(gpu: bool) -> String {
    format!("llama.cpp-{VERSION}-{}", if gpu { "cuda" } else { "cpu" })
}

struct Staging(PathBuf);
impl Staging {
    fn new(runtime: &Path) -> Result<Self> {
        let dir = runtime.join(format!(".partial-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).context("Не удалось создать папку движка")?;
        Ok(Self(dir))
    }
    fn publish(&self, runtime: &Path, gpu: bool) -> Result<PathBuf> {
        ensure!(!find_in(&self.0).is_empty(), "В архиве нет llama-server");
        let mut target = runtime.join(folder(gpu));
        if target.exists() {
            target = runtime.join(format!("{}-{}", folder(gpu), uuid::Uuid::new_v4()));
        }
        fs::rename(&self.0, &target)?;
        find_in(&target).into_iter().next().context("Движок не найден после установки")
    }
}
impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn adopt(exe: &Path, runtime: &Path, gpu: bool) -> Result<PathBuf> {
    let staging = Staging::new(runtime)?;
    // Движок — плоская папка с EXE и DLL.
    for entry in fs::read_dir(exe.parent().context("Нет папки")?)?.flatten() {
        let name = entry.file_name();
        let lower = name.to_string_lossy().to_ascii_lowercase();
        if lower.ends_with(".dll") || lower.ends_with(".exe") || lower == SERVER {
            fs::copy(entry.path(), staging.0.join(name))?;
        }
    }
    staging.publish(runtime, gpu)
}

fn download(runtime: &Path, gpu: bool, out: &Outbox, stop: &AtomicBool) -> Result<PathBuf> {
    let assets = if gpu { CUDA } else { CPU };
    let total: u64 = assets.iter().map(|a| a.bytes).sum();
    let mut done = 0;
    let mut archives = Vec::new();
    for asset in assets {
        archives.push(download::fetch(asset, runtime, stop, |n| {
            let n = done + n;
            out.progress(
                format!("Скачиваю движок · {} из {} МБ", n / 1_000_000, total / 1_000_000),
                Some(n as f32 / total as f32),
            )
        })?);
        done += asset.bytes;
    }
    out.progress("Распаковываю движок", None);
    let staging = Staging::new(runtime)?;
    for zip in &archives {
        extract(zip, &staging.0).context("Не удалось распаковать движок")?;
    }
    let exe = staging.publish(runtime, gpu)?;
    for zip in archives {
        let _ = fs::remove_file(zip);
    }
    Ok(exe)
}

fn extract(zip: &Path, destination: &Path) -> Result<()> {
    let mut archive = zip::ZipArchive::new(File::open(zip)?)?;
    for index in 0..archive.len() {
        let mut item = archive.by_index(index)?;
        // enclosed_name отбрасывает пути, выходящие за пределы папки.
        let Some(relative) = item.enclosed_name() else {
            continue;
        };
        let output = destination.join(relative);
        if item.is_dir() {
            fs::create_dir_all(&output)?;
            continue;
        }
        if let Some(parent) = output.parent() {
            fs::create_dir_all(parent)?;
        }
        std::io::copy(&mut item, &mut File::create(&output)?)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake(dir: &Path, cuda: bool) -> PathBuf {
        fs::create_dir_all(dir).unwrap();
        let exe = dir.join(SERVER);
        fs::write(&exe, b"MZ").unwrap();
        File::options().write(true).open(&exe).unwrap().set_len(3_000_000).unwrap();
        if cuda {
            fs::write(dir.join("ggml-cuda.dll"), b"MZ").unwrap();
        }
        exe
    }

    #[test]
    fn prefers_the_pinned_version_and_skips_unfinished_installs() {
        let root = std::env::temp_dir().join(format!("Тест движка {}", uuid::Uuid::new_v4()));
        fake(&root.join(".partial-1"), false);
        assert!(find_in(&root).is_empty());
        let other = fake(&root.join("llama.cpp-b1"), false);
        let pinned = fake(&root.join(folder(true)).join("bin"), true);
        assert_eq!(find_in(&root), [pinned.clone(), other]);
        assert!(has_cuda(&pinned));
        fs::write(root.join("ggml-rpc-server.exe"), b"MZ").unwrap();
        assert_eq!(find_in(&root).len(), 2);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn old_engine_is_copied_into_the_app_folder() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let old = fake(&root.join("old").join(folder(true)), true);
        let runtime = root.join("Runtime");
        let exe = adopt(&old, &runtime, true).unwrap();
        assert_eq!(exe, runtime.join(folder(true)).join(SERVER));
        assert!(has_cuda(&exe) && old.is_file());
        assert!(!fs::read_dir(&runtime).unwrap().flatten().any(|e| {
            e.file_name().to_string_lossy().starts_with(".partial-")
        }));
        fs::remove_dir_all(root).unwrap();
    }
}
