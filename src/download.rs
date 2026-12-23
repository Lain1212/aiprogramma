use crate::platform;
use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Condvar, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Clone, Copy, Debug)]
pub struct Asset<'a> {
    pub name: &'a str,
    pub url: &'a str,
    pub bytes: u64,
    pub sha256: &'a str,
}

struct Partial {
    file: File,
    digest: Sha256,
    have: u64,
}

impl Partial {
    fn open(path: &Path, limit: u64, stop: &AtomicBool) -> Result<Self> {
        let mut options = File::options();
        options.read(true).write(true).create(true).truncate(false);
        let mut file = platform::deny_writers(&mut options)
            .open(path)
            .with_context(|| format!("Не удалось записать {}", path.display()))?;
        let mut part = Self { digest: Sha256::new(), have: 0, file: file.try_clone()? };
        let mut buf = vec![0; 1024 * 1024];
        loop {
            check(stop)?;
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            part.digest.update(&buf[..n]);
            part.have += n as u64;
        }
        if part.have > limit {
            part.restart()?;
        }
        Ok(part)
    }

    fn restart(&mut self) -> Result<()> {
        self.file.set_len(0)?;
        self.file.seek(SeekFrom::Start(0))?;
        self.digest = Sha256::new();
        self.have = 0;
        Ok(())
    }
}

static TAKEN: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static FREE: Condvar = Condvar::new();

/// Право писать файл. Один и тот же файл бывает нужен двум загрузкам сразу: у обычной модели и
/// модели без цензуры общее зрение. Вторая подождёт первую и возьмёт готовое.
struct Turn(PathBuf);

impl Turn {
    fn wait(path: &Path, stop: &AtomicBool) -> Result<Self> {
        let mut taken = TAKEN.lock().unwrap_or_else(PoisonError::into_inner);
        while taken.iter().any(|known| known == path) {
            check(stop)?;
            let waited = FREE.wait_timeout(taken, Duration::from_millis(200));
            (taken, _) = waited.unwrap_or_else(PoisonError::into_inner);
        }
        taken.push(path.to_owned());
        Ok(Self(path.to_owned()))
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        TAKEN.lock().unwrap_or_else(PoisonError::into_inner).retain(|known| *known != self.0);
        FREE.notify_all();
    }
}

fn check(stop: &AtomicBool) -> Result<()> {
    ensure!(!stop.load(Ordering::Acquire), "Загрузка остановлена");
    Ok(())
}

pub fn free_space(dir: &Path) -> Option<u64> {
    let dir = std::path::absolute(dir).ok()?;
    let disks = sysinfo::Disks::new_with_refreshed_list();
    disks
        .iter()
        .filter(|d| dir.starts_with(d.mount_point()))
        .max_by_key(|d| d.mount_point().as_os_str().len())
        .map(|d| d.available_space())
}

pub fn fetch(
    asset: &Asset,
    dir: &Path,
    stop: &AtomicBool,
    mut progress: impl FnMut(u64),
) -> Result<PathBuf> {
    fs::create_dir_all(dir).with_context(|| format!("Нет доступа к {}", dir.display()))?;
    let target = dir.join(asset.name);
    let _turn = Turn::wait(&target, stop)?;
    if let Ok(meta) = fs::metadata(&target) {
        ensure!(
            meta.len() == asset.bytes,
            "В папке {} уже лежит другой файл {}. Уберите его и повторите.",
            dir.display(),
            asset.name
        );
        return Ok(target);
    }
    let path = dir.join(format!("{}.part", asset.name));
    let mut part = Partial::open(&path, asset.bytes, stop)?;
    if let Some(free) = free_space(dir) {
        let need = asset.bytes - part.have;
        ensure!(
            free > need + 500_000_000,
            "Не хватает места на диске: нужно {:.1} ГБ, свободно {:.1} ГБ",
            need as f64 / 1e9 + 0.5,
            free as f64 / 1e9
        );
    }
    let mut failures = 0;
    while part.have < asset.bytes {
        let before = part.have;
        if let Err(e) = attempt(asset, &mut part, stop, &mut progress) {
            check(stop)?;
            failures = if part.have > before { 1 } else { failures + 1 };
            if failures >= 5 {
                return Err(e);
            }
            for _ in 0..failures * 10 {
                check(stop)?;
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
    part.file.sync_all()?;
    let digest = format!("{:x}", part.digest.clone().finalize());
    drop(part);
    if digest != asset.sha256 {
        let _ = fs::remove_file(&path);
        bail!("Файл {} скачался с ошибкой. Попробуйте ещё раз.", asset.name)
    }
    platform::publish_new(&path, &target)?;
    Ok(target)
}

fn attempt(
    asset: &Asset,
    part: &mut Partial,
    stop: &AtomicBool,
    progress: &mut dyn FnMut(u64),
) -> Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let mut request = Box::pin(receive(asset, part, progress));
            loop {
                check(stop)?;
                let tick = Duration::from_millis(100);
                if let Ok(result) = tokio::time::timeout(tick, &mut request).await {
                    return result;
                }
            }
        })
}

async fn receive(
    asset: &Asset<'_>,
    part: &mut Partial,
    progress: &mut dyn FnMut(u64),
) -> Result<()> {
    let client = reqwest::Client::builder()
        .user_agent("LocalPC-Agent")
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(45))
        .build()?;
    let mut request = client.get(asset.url);
    if part.have > 0 {
        request = request.header(reqwest::header::RANGE, format!("bytes={}-", part.have));
    }
    let mut response = request
        .send()
        .await
        .map_err(reqwest::Error::without_url)
        .context("Нет связи с сервером загрузки. Проверьте интернет.")?;
    match response.status().as_u16() {
        206 => {
            let range = response.headers().get(reqwest::header::CONTENT_RANGE);
            let start = format!("bytes {}-", part.have);
            ensure!(
                range.and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with(&start)),
                "Сервер продолжил загрузку не с того места"
            );
        }
        200 => part.restart()?,
        code => bail!("Сервер загрузки ответил ошибкой {code}"),
    }
    let mut shown = 0;
    while let Some(bytes) = response
        .chunk()
        .await
        .map_err(reqwest::Error::without_url)
        .context("Соединение прервалось")?
    {
        ensure!(bytes.len() as u64 <= asset.bytes - part.have, "Неверный размер файла");
        part.file.write_all(&bytes).context("Не удалось записать файл на диск")?;
        part.digest.update(&bytes);
        part.have += bytes.len() as u64;
        if part.have - shown >= 2_000_000 || part.have == asset.bytes {
            shown = part.have;
            progress(part.have);
        }
    }
    ensure!(part.have == asset.bytes, "Соединение прервалось");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::BufRead, io::BufReader, net::TcpListener, thread};

    fn server(body: &'static [u8], cut: usize) -> (&'static str, thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        let worker = thread::spawn(move || {
            let mut seen = Vec::new();
            for part in 0..2 {
                let (mut s, _) = listener.accept().unwrap();
                let mut range = String::new();
                for line in BufReader::new(s.try_clone().unwrap()).lines() {
                    let line = line.unwrap();
                    if line.is_empty() {
                        break;
                    }
                    if line.to_lowercase().starts_with("range:") {
                        range = line[6..].trim().to_owned();
                    }
                }
                let answer = if part == 0 {
                    format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len())
                } else {
                    format!(
                        "HTTP/1.1 206 Partial\r\nContent-Range: bytes {cut}-{}/{}\r\nContent-Length: {}\r\n\r\n",
                        body.len() - 1,
                        body.len(),
                        body.len() - cut
                    )
                };
                s.write_all(answer.as_bytes()).unwrap();
                s.write_all(if part == 0 { &body[..cut] } else { &body[cut..] }).unwrap();
                seen.push(range);
            }
            seen
        });
        (url.leak(), worker)
    }

    fn asset(url: &'static str, body: &[u8]) -> Asset<'static> {
        let sha256 = format!("{:x}", Sha256::digest(body)).leak();
        Asset { name: "model.bin", url, bytes: body.len() as u64, sha256 }
    }

    #[test]
    fn resumes_after_a_broken_connection() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let body = b"0123456789abcdef".repeat(4000).leak();
        let (url, worker) = server(body, 20000);
        let file = asset(url, body);
        let path = fetch(&file, &dir, &AtomicBool::new(false), |_| ()).unwrap();
        assert_eq!(fs::read(&path).unwrap(), body);
        assert_eq!(worker.join().unwrap(), ["", "bytes=20000-"]);
        assert!(!dir.join("model.bin.part").exists());
        assert_eq!(fetch(&file, &dir, &AtomicBool::new(false), |_| ()).unwrap(), path);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn two_downloads_of_one_file_share_it() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let body = b"0123456789abcdef".repeat(4000).leak();
        let (url, worker) = server(body, 20000);
        let file = asset(url, body);
        let get = || fetch(&file, &dir, &AtomicBool::new(false), |_| ()).unwrap();
        let (one, two) = thread::scope(|scope| {
            let (one, two) = (scope.spawn(get), scope.spawn(get));
            (one.join().unwrap(), two.join().unwrap())
        });
        assert!(one == two && fs::read(&one).unwrap() == body);
        assert_eq!(worker.join().unwrap().len(), 2, "скачано один раз");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn wrong_content_is_never_published() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        let file = asset("http://127.0.0.1:9/", b"right");
        fs::write(dir.join("model.bin.part"), b"wrong").unwrap();
        assert!(fetch(&file, &dir, &AtomicBool::new(false), |_| ()).is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        let stopped = fetch(&file, &dir, &AtomicBool::new(true), |_| ()).unwrap_err();
        assert!(stopped.to_string().contains("остановлена"));
        fs::write(dir.join("model.bin"), b"user file").unwrap();
        assert!(fetch(&file, &dir, &AtomicBool::new(false), |_| ()).is_err());
        assert_eq!(fs::read(dir.join("model.bin")).unwrap(), b"user file");
        fs::remove_dir_all(dir).unwrap();
    }
}
