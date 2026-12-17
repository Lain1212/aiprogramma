use anyhow::{anyhow, Context, Result};
use reqwest::blocking::Client;
use serde::Serialize;
use serde_json::Value;
use std::{
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Cursor, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{atomic::{AtomicBool, Ordering}, mpsc::Sender, Arc},
    thread,
    time::{Duration, Instant},
};
use zip::ZipArchive;
use sha2::{Digest, Sha256};

pub const SERVER_PORT: u16 = 18085;
pub const ENGINE_VERSION: &str = "b13418";
const CPU: &[(&str, &str)] = &[
    ("llama-b13418-bin-win-cpu-x64.zip", "04e64b1c07fb7ef70a332fcb6ed44accbc444ef56600b3b4046cfdbf870d36b9"),
];
const CUDA: &[(&str, &str)] = &[
    ("llama-b13418-bin-win-cuda-12.4-x64.zip", "cf3b381c1ecfa6bbbc8b77b981eb7c2086aec6a9a7db4ed8962a9ec1e2be0e1b"),
    ("cudart-llama-bin-win-cuda-12.4-x64.zip", "8c79a9b226de4b3cacfd1f83d24f962d0773be79f1e7b75c6af4ded7e32ae1d6"),
];

pub fn runtime_root() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_owned))
        .unwrap_or_else(|| PathBuf::from(".")).join("Runtime")
}

pub fn resolve_server(configured: &str, roots: &[PathBuf]) -> Option<String> {
    let path = configured.trim().trim_matches('"');
    if Path::new(path).is_file() { return Some(path.to_owned()); }
    roots.iter().find_map(|root| find_server_executable(root))
        .map(|p| p.to_string_lossy().into_owned())
}

#[derive(Debug)]
pub enum RuntimeEvent {
    Ready(Result<(), String>),
    Token(String),
    Complete(Result<(), String>),
    EngineInstalled(Result<String, String>),
    Status(String),
}

#[derive(Clone, Serialize)]
pub struct ApiMessage {
    pub role: String,
    pub content: String,
}

pub fn validate_model_path(path: &str) -> Result<()> {
    let model = Path::new(path);
    if !model.is_file() { return Err(anyhow!("Файл модели не найден: {path}")); }
    if model.extension().and_then(|s| s.to_str()).map(|s| s.eq_ignore_ascii_case("gguf")) != Some(true) {
        return Err(anyhow!("Выбери файл с расширением .gguf"));
    }
    Ok(())
}

pub fn spawn_server(exe_path: &str, model_path: &str, context: usize, gpu_layers: usize) -> Result<Child> {
    validate_model_path(model_path)?;
    if !Path::new(exe_path).is_file() { return Err(anyhow!("Не найден llama-server.exe: {exe_path}")); }

    let log_path = Path::new(exe_path).parent().unwrap_or_else(|| Path::new("." )).join("llama-server.log");
    let log = OpenOptions::new().create(true).append(true).open(&log_path)
        .with_context(|| format!("Не удалось открыть журнал: {}", log_path.display()))?;
    let err_log = log.try_clone()?;

    let mut command = Command::new(exe_path);
    command
        .arg("--model").arg(model_path)
        .arg("--host").arg("127.0.0.1")
        .arg("--port").arg(SERVER_PORT.to_string())
        .arg("--ctx-size").arg(context.to_string())
        .arg("--n-gpu-layers").arg(gpu_layers.to_string())
        .arg("--batch-size").arg("32")
        .arg("--ubatch-size").arg("32")
        .arg("--parallel").arg("1")
        .arg("--threads").arg(std::thread::available_parallelism().map(|n| n.get().saturating_sub(2).max(1)).unwrap_or(4).to_string())
        .arg("--load-mode").arg("mmap")
        .arg("--lazy-mode").arg("on")
        .arg("--jinja")
        .arg("--no-warmup")
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(err_log));

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }

    command.spawn().context("Не удалось запустить llama-server")
}

pub fn wait_for_server(sender: Sender<RuntimeEvent>) {
    thread::spawn(move || {
        let client = match Client::builder().connect_timeout(Duration::from_secs(2)).timeout(Duration::from_secs(3)).build() {
            Ok(c) => c,
            Err(e) => { let _ = sender.send(RuntimeEvent::Ready(Err(e.to_string()))); return; }
        };
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(180) {
            match client.get(format!("http://127.0.0.1:{SERVER_PORT}/health")).send() {
                Ok(response) if response.status().is_success() => {
                    let _ = sender.send(RuntimeEvent::Ready(Ok(())));
                    return;
                }
                _ => thread::sleep(Duration::from_millis(800)),
            }
        }
        let _ = sender.send(RuntimeEvent::Ready(Err("llama.cpp не ответил за 3 минуты. Проверь журнал Runtime\\llama-server.log.".into())));
    });
}

pub fn stream_chat(messages: Vec<ApiMessage>, max_tokens: usize, sender: Sender<RuntimeEvent>, cancelled: Arc<AtomicBool>) {
    thread::spawn(move || {
        let client = match Client::builder().connect_timeout(Duration::from_secs(10)).build() {
            Ok(client) => client,
            Err(error) => { let _ = sender.send(RuntimeEvent::Complete(Err(error.to_string()))); return; }
        };
        let body = serde_json::json!({
            "model": "local-model",
            "messages": messages,
            "stream": true,
            "temperature": 0.65,
            "max_tokens": max_tokens,
        });
        let response = match client.post(format!("http://127.0.0.1:{SERVER_PORT}/v1/chat/completions")).json(&body).send() {
            Ok(response) => response,
            Err(error) => { let _ = sender.send(RuntimeEvent::Complete(Err(format!("Не удалось связаться с моделью: {error}")))); return; }
        };
        if !response.status().is_success() {
            let status = response.status();
            let details = response.text().unwrap_or_default();
            let _ = sender.send(RuntimeEvent::Complete(Err(format!("llama.cpp вернул {status}: {details}"))));
            return;
        }

        let mut reader = BufReader::new(response);
        let mut line = String::new();
        loop {
            if cancelled.load(Ordering::Relaxed) {
                let _ = sender.send(RuntimeEvent::Complete(Err("Генерация остановлена.".into())));
                return;
            }
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    if let Some(data) = line.strip_prefix("data:").map(str::trim) {
                        if data == "[DONE]" { break; }
                        if let Ok(value) = serde_json::from_str::<Value>(data) {
                            if let Some(token) = value["choices"][0]["delta"]["content"].as_str() {
                                if !token.is_empty() { let _ = sender.send(RuntimeEvent::Token(token.to_owned())); }
                            }
                        }
                    }
                }
                Err(error) => { let _ = sender.send(RuntimeEvent::Complete(Err(format!("Ошибка чтения ответа модели: {error}")))); return; }
            }
        }
        let _ = sender.send(RuntimeEvent::Complete(Ok(())));
    });
}

pub fn download_engine(sender: Sender<RuntimeEvent>, runtime_root: PathBuf, cuda: bool) {
    thread::spawn(move || {
        let result = (|| -> Result<String> {
            fs::create_dir_all(&runtime_root).context("Не удалось создать папку движка")?;
            let archives = if cuda { CUDA } else { CPU };
            let variant = if cuda { "cuda" } else { "cpu" };
            let id = uuid::Uuid::new_v4();
            let staging = runtime_root.join(format!(".partial-{id}"));
            let destination = runtime_root.join(format!("llama.cpp-{ENGINE_VERSION}-{variant}-{id}"));
            let client = Client::builder().connect_timeout(Duration::from_secs(20)).timeout(Duration::from_secs(20 * 60)).build()?;
            fs::create_dir(&staging)?;
            let install = (|| -> Result<PathBuf> {
                for (index, (file, hash)) in archives.iter().enumerate() {
                    let url = format!("https://github.com/ggml-org/llama.cpp/releases/download/{ENGINE_VERSION}/{file}");
                    let _ = sender.send(RuntimeEvent::Status(format!("Скачиваю llama.cpp ({}/{})…", index + 1, archives.len())));
                    let bytes = client.get(url).send().context("Не удалось скачать llama.cpp с GitHub")?
                        .error_for_status()?.bytes().context("Не удалось прочитать архив движка")?;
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
    });
}

fn extract_zip(bytes: &[u8], destination: &Path) -> Result<()> {
    let cursor = Cursor::new(bytes);
    let mut archive = ZipArchive::new(cursor)?;
    for index in 0..archive.len() {
        let mut item = archive.by_index(index)?;
        let Some(relative) = item.enclosed_name().map(PathBuf::from) else { continue; };
        let output = destination.join(relative);
        if item.is_dir() {
            fs::create_dir_all(&output)?;
            continue;
        }
        if let Some(parent) = output.parent() { fs::create_dir_all(parent)?; }
        let mut file = File::create(&output)?;
        std::io::copy(&mut item, &mut file)?;
        file.flush()?;
    }
    Ok(())
}

pub fn find_server_executable(root: &Path) -> Option<PathBuf> {
    let direct = root.join("llama-server.exe");
    if direct.is_file() { return Some(direct); }
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = fs::read_dir(dir) else { continue; };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if !path.is_symlink() && !entry.file_name().to_string_lossy().starts_with(".partial-") {
                    pending.push(path);
                }
            }
            else if path.is_file() && path.file_name().and_then(|s| s.to_str()).map(|s| s.eq_ignore_ascii_case("llama-server.exe")) == Some(true) { return Some(path); }
        }
    }
    None
}

pub fn stop_server(child: &mut Option<Child>) {
    if let Some(mut process) = child.take() {
        let _ = process.kill();
        let _ = process.wait();
    }
}



#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_moved_runtime_and_respects_manual_selection() {
        let root = std::env::temp_dir().join(format!("Тест движка {}", uuid::Uuid::new_v4()));
        let roots = [root.join("Runtime"), root.join("legacy")];
        let portable = roots[0].join("llama.cpp").join("bin").join("llama-server.exe");
        let manual = roots[1].join("llama-server.exe");
        for exe in [&portable, &manual] {
            fs::create_dir_all(exe.parent().unwrap()).unwrap();
            fs::write(exe, []).unwrap();
        }
        let quoted = format!(" \"{}\" ", manual.display());
        assert_eq!(resolve_server(&quoted, &roots).map(PathBuf::from), Some(manual.clone()));
        assert_eq!(resolve_server("missing.exe", &roots).map(PathBuf::from), Some(portable.clone()));
        fs::remove_file(portable).unwrap();
        assert_eq!(resolve_server("", &roots).map(PathBuf::from), Some(manual));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ignores_interrupted_installations() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let unfinished = root.join(".partial-test");
        fs::create_dir_all(&unfinished).unwrap();
        fs::write(unfinished.join("llama-server.exe"), []).unwrap();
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
