use crate::runtime::RuntimeEvent;
use anyhow::{Context, Result, anyhow};
use reqwest::blocking::Client;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::mpsc::Sender,
    thread,
    time::Duration,
};
use zip::ZipArchive;
pub const ENGINE_VERSION: &str = "b13418";
const CPU: &[(&str, &str)] = &[(
    "llama-b13418-bin-win-cpu-x64.zip",
    "04e64b1c07fb7ef70a332fcb6ed44accbc444ef56600b3b4046cfdbf870d36b9",
)];
const CUDA: &[(&str, &str)] = &[
    (
        "llama-b13418-bin-win-cuda-12.4-x64.zip",
        "cf3b381c1ecfa6bbbc8b77b981eb7c2086aec6a9a7db4ed8962a9ec1e2be0e1b",
    ),
    (
        "cudart-llama-bin-win-cuda-12.4-x64.zip",
        "8c79a9b226de4b3cacfd1f83d24f962d0773be79f1e7b75c6af4ded7e32ae1d6",
    ),
];

pub fn runtime_root() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_owned))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Runtime")
}

fn pe(path: &Path, min: u64) -> bool {
    let Ok(mut f) = File::open(path) else {
        return false;
    };
    let mut magic = [0; 2];
    f.metadata().is_ok_and(|m| m.is_file() && m.len() >= min)
        && f.read_exact(&mut magic).is_ok()
        && magic == *b"MZ"
}
pub fn valid(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|x| x.eq_ignore_ascii_case("llama-server.exe"))
        && pe(path, 4096)
        && (pe(&path.with_file_name("llama-server-impl.dll"), 1024 * 1024)
            || pe(path, 2 * 1024 * 1024))
}
pub fn resolve_server(configured: &str, roots: &[PathBuf]) -> Option<String> {
    let path = Path::new(configured.trim().trim_matches('"'));
    let found = if valid(path) {
        Some(path.to_owned())
    } else {
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| p.join("llama-server.exe"))
            .filter(|p| valid(p))
            .or_else(|| roots.iter().find_map(|root| find_server_executable(root)))
    }?;
    Some(
        std::path::absolute(found)
            .ok()?
            .to_string_lossy()
            .into_owned(),
    )
}
pub fn locate(configured: &str) -> Option<String> {
    let mut roots = vec![
        runtime_root(),
        Path::new(crate::storage::APP_ROOT).join("Runtime"),
        PathBuf::from(r"D:\AI\llama-server"),
        PathBuf::from(r"D:\AI\Runtime"),
        PathBuf::from(r"D:\AI\llama.cpp"),
    ];
    if let Some(dir) = std::env::var_os("LOCALAPPDATA") {
        roots.push(PathBuf::from(dir).join("LocalPC-Agent/Runtime"))
    }
    resolve_server(configured, &roots).or_else(|| {
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path)
            .filter(|p| p.is_absolute())
            .map(|p| p.join("llama-server.exe"))
            .find(|p| valid(p))
            .map(|p| p.to_string_lossy().into_owned())
    })
}

pub fn download_engine(
    sender: Sender<RuntimeEvent>,
    runtime_root: PathBuf,
    cuda: bool,
) -> Result<()> {
    thread::Builder::new().name("installer".into()).spawn(move || {
        let result = (|| -> Result<String> {
            let id=uuid::Uuid::new_v4();
            let folder=format!(".partial-{id}");
            let runtime_root=if fs::create_dir_all(&runtime_root).and_then(|_|fs::create_dir(runtime_root.join(&folder))).is_ok(){runtime_root}else{
                let local=PathBuf::from(std::env::var_os("LOCALAPPDATA").context("Нет доступной папки Runtime")?).join("LocalPC-Agent/Runtime");
                fs::create_dir_all(local.join(&folder)).context("Не удалось создать папку движка")?;
                local
            };
            let archives = if cuda { CUDA } else { CPU };
            let variant = if cuda { "cuda" } else { "cpu" };
            let staging=runtime_root.join(folder);
            let destination = runtime_root.join(format!("llama.cpp-{ENGINE_VERSION}-{variant}-{id}"));
            let client = Client::builder().connect_timeout(Duration::from_secs(20)).timeout(Duration::from_secs(20 * 60)).build()?;

            let install = (|| -> Result<PathBuf> {
                for (index, (file, hash)) in archives.iter().enumerate() {
                    let url = format!("https://github.com/ggml-org/llama.cpp/releases/download/{ENGINE_VERSION}/{file}");
                    let _ = sender.send(RuntimeEvent::Status(format!("Скачиваю llama.cpp ({}/{})…", index + 1, archives.len())));
                    let mut response = client.get(url).send().context("Не удалось скачать llama.cpp с GitHub")?
                        .error_for_status()?;
                    let mut bytes=Vec::new();
                    let mut buf=[0;65536];
                    loop {
                        let n=response.read(&mut buf)?;
                        if n==0 {break}
                        bytes.extend_from_slice(&buf[..n]);
                        if bytes.len()>512*1024*1024 {return Err(anyhow!("Слишком большой архив"))}
                        if bytes.len()%(8*1024*1024)<n {
                            let _=sender.send(RuntimeEvent::Status(format!("Загрузка {}/{} · {} МБ",index+1,archives.len(),bytes.len()/1_000_000)));
                        }
                    }
                    if format!("{:x}", Sha256::digest(&bytes)) != *hash {
                        return Err(anyhow!("Не совпала контрольная сумма {file}"));
                    }
                    extract_zip(&bytes, &staging).context("Не удалось распаковать движок")?;
                }
                let exe = find_server_executable(&staging).context("В архиве нет llama-server.exe")?;
                let installed = destination.join(exe.strip_prefix(&staging)?);
                fs::rename(&staging, &destination)?;
                Ok(installed)
            })();
            if install.is_err() { let _ = fs::remove_dir_all(&staging); }
            let exe = install?;
            Ok(exe.to_string_lossy().to_string())
        })();
        let _ = sender.send(RuntimeEvent::EngineInstalled(result.map_err(|e| format!("{e:#}"))));
    })?;
    Ok(())
}

fn extract_zip(bytes: &[u8], destination: &Path) -> Result<()> {
    let cursor = Cursor::new(bytes);
    let mut archive = ZipArchive::new(cursor)?;
    for index in 0..archive.len() {
        let mut item = archive.by_index(index)?;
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
        let mut file = File::create(&output)?;
        std::io::copy(&mut item, &mut file)?;
        file.flush()?;
    }
    Ok(())
}

pub fn find_server_executable(root: &Path) -> Option<PathBuf> {
    let direct = root.join("llama-server.exe");
    if valid(&direct) {
        return Some(direct);
    }
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if path.components().count() < root.components().count() + 6
                    && !path.is_symlink()
                    && !entry.file_name().to_string_lossy().starts_with(".partial-")
                {
                    pending.push(path);
                }
            } else if valid(&path) {
                return Some(path);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_moved_runtime_and_respects_manual_selection() {
        let root = std::env::temp_dir().join(format!("Тест движка {}", uuid::Uuid::new_v4()));
        let roots = [root.join("Runtime"), root.join("legacy")];
        let portable = roots[0]
            .join("llama.cpp")
            .join("bin")
            .join("llama-server.exe");
        let manual = roots[1].join("llama-server.exe");
        for exe in [&portable, &manual] {
            fs::create_dir_all(exe.parent().unwrap()).unwrap();
            fs::write(exe, b"MZ").unwrap();
            File::options()
                .write(true)
                .open(exe)
                .unwrap()
                .set_len(3_000_000)
                .unwrap();
        }
        let quoted = format!(" \"{}\" ", manual.display());
        assert_eq!(
            resolve_server(&quoted, &roots).map(PathBuf::from),
            Some(manual.clone())
        );
        assert_eq!(
            resolve_server("missing.exe", &roots).map(PathBuf::from),
            Some(portable.clone())
        );
        fs::remove_file(portable).unwrap();
        assert_eq!(resolve_server("", &roots).map(PathBuf::from), Some(manual));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ignores_interrupted_installations() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let unfinished = root.join(".partial-test");
        fs::create_dir_all(&unfinished).unwrap();
        let exe = unfinished.join("llama-server.exe");
        fs::write(&exe, b"MZ").unwrap();
        File::options()
            .write(true)
            .open(exe)
            .unwrap()
            .set_len(3_000_000)
            .unwrap();
        assert!(find_server_executable(&root).is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "Set LLAMA_CPU_ZIP to the official CPU archive to test offline extraction"]
    fn extracts_official_cpu_archive() -> Result<()> {
        let bytes = fs::read(std::env::var("LLAMA_CPU_ZIP")?)?;
        assert_eq!(format!("{:x}", Sha256::digest(&bytes)), CPU[0].1);
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        extract_zip(&bytes, &root)?;
        let exe = find_server_executable(&root).context("missing server")?;
        assert!(exe.with_file_name("llama.dll").is_file());
        fs::remove_dir_all(root)?;
        Ok(())
    }
}

#[test]
fn rejects_rpc_and_incomplete_loader() {
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&root).unwrap();
    let rpc = root.join("ggml-rpc-server.exe");
    fs::write(&rpc, b"MZ").unwrap();
    File::options()
        .write(true)
        .open(&rpc)
        .unwrap()
        .set_len(3_000_000)
        .unwrap();
    let loader = root.join("llama-server.exe");
    fs::write(&loader, b"MZ").unwrap();
    File::options()
        .write(true)
        .open(&loader)
        .unwrap()
        .set_len(10240)
        .unwrap();
    assert!(resolve_server(rpc.to_str().unwrap(), std::slice::from_ref(&root)).is_none());
    fs::remove_dir_all(root).unwrap();
}
