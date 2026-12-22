use super::ear;
use crate::{
    download::{self, Asset},
    engine::extract,
    paths, platform,
    progress::Progress,
};
use anyhow::{Context, Result, bail, ensure};
use reqwest::blocking::{Client, multipart};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::AtomicBool,
    thread,
    time::{Duration, Instant},
};

const PROGRAM: Asset = Asset {
    // Сборка без «portable» собрана под процессор сервера и на других падает.
    name: "audio-v0.9.9-bin-windows-x64-cpu-portable.zip",
    url: "https://github.com/0xShug0/audio.cpp/releases/download/v0.9.9/audio-v0.9.9-bin-windows-x64-cpu-portable.zip",
    bytes: 42_075_187,
    sha256: "ff5bd6f59d5ab11b765f0b1253df74da63b4edf153845d68064ddfa2decc410f",
};
const EARS: Asset = Asset {
    name: "gigaam-v4-rnnt-q8_0.gguf",
    url: "https://huggingface.co/amx-community/GigaAM-v4-GGUF/resolve/02bb829817f9ae563a8ca8c6b91bb42f62e11524/gigaam-v4-rnnt-q8_0.gguf",
    bytes: 270_912_032,
    sha256: "14ad051b9e61a732aca2b7de8466553a64a6d6749341f2440cc5afa59c4ebe53",
};
const MOUTH: Asset = Asset {
    name: "gigaedge-tts-f32.gguf",
    url: "https://huggingface.co/amx-community/GigaEdge-TTS-GGUF/resolve/dd803565303cc04039d1d35c599b16e125a43db0/gigaedge-tts-f32.gguf",
    bytes: 306_263_584,
    sha256: "ff250ee4c1ab6f22404e5d7ad2edf949c991bb1819bca7f1adef4bdf7e911ab1",
};
const ASSETS: [&Asset; 3] = [&PROGRAM, &EARS, &MOUTH];

const EXE: &str = "audiocpp_server.exe";
// Движок держит запас памяти под каждую длину фразы и возвращает его, только когда выгружает модель.
const REST: Duration = Duration::from_secs(60);

pub fn megabytes() -> u64 {
    ASSETS.iter().map(|a| a.bytes).sum::<u64>() / 1_000_000
}

pub fn folder() -> PathBuf {
    paths::runtime().join("voice-0.9.9")
}

pub fn installed(dir: &Path) -> bool {
    let whole = |a: &Asset| fs::metadata(dir.join(a.name)).is_ok_and(|m| m.len() == a.bytes);
    let unpacked = dir.join(EXE).is_file() && !dir.join(PROGRAM.name).exists();
    unpacked && whole(&EARS) && whole(&MOUTH)
}

#[cfg(target_arch = "x86_64")]
fn suits() -> bool {
    is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma")
}
#[cfg(not(target_arch = "x86_64"))]
fn suits() -> bool {
    false
}

pub fn install(dir: &Path, out: &Progress, stop: &AtomicBool) -> Result<PathBuf> {
    ensure!(suits(), "Для голоса нужен процессор с AVX2, это почти все с 2014 года. У этого его нет");
    let total: u64 = ASSETS.iter().map(|a| a.bytes).sum();
    let mut done = 0;
    for asset in ASSETS {
        download::fetch(asset, dir, stop, |n| {
            let n = done + n;
            let label = format!("{} из {} МБ", n / 1_000_000, total / 1_000_000);
            out.tell(label, Some(n as f32 / total as f32))
        })?;
        done += asset.bytes;
    }
    let zip = dir.join(PROGRAM.name);
    let needed = |name: &Path| {
        name == Path::new(EXE) || name == Path::new("LICENSE") || {
            name.components().count() == 1 && name.extension().is_some_and(|x| x == "dll")
        }
    };
    extract(&zip, dir, needed).context("Не удалось распаковать движок голоса")?;
    fs::remove_file(zip)?;
    ensure!(installed(dir), "В архиве нет движка голоса");
    Ok(dir.to_owned())
}

pub struct Sound {
    pub samples: Vec<i16>,
    pub rate: u32,
}

pub struct Engine {
    process: platform::Process,
    client: Client,
    url: String,
}

impl Engine {
    pub fn start(dir: &Path, threads: usize) -> Result<Self> {
        ensure!(installed(dir), "Голос ещё не скачан");
        let port = TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port();
        let part = |id: &str, family: &str, asset: &Asset, task: &str| {
            json!({"id":id,"family":family,"path":asset.name,"task":task,"mode":"offline"})
        };
        let config = json!({
            "host": "127.0.0.1", "port": port, "backend": "cpu", "threads": threads,
            "lazy_load": true, "idle_unload_ms": REST.as_millis() as u64,
            "models": [
                part("ears", "gigaam_asr", &EARS, "asr"),
                part("mouth", "gigaedge_tts", &MOUTH, "tts"),
            ],
        });
        platform::write_atomic(&dir.join("server.json"), config.to_string().as_bytes())?;
        let log = File::create(dir.join("voice.log"))?;
        let mut command = Command::new(dir.join(EXE));
        command
            .current_dir(dir)
            .args(["--config", "server.json", "--no-ui"])
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log);
        let process =
            platform::Process::spawn(&mut command).context("Движок голоса не запустился")?;
        let client = Client::builder().no_proxy().timeout(Duration::from_secs(60)).build()?;
        let mut engine = Self { process, client, url: format!("http://127.0.0.1:{port}") };
        let start = Instant::now();
        while engine.client.get(format!("{}/health", engine.url)).send().is_err() {
            ensure!(engine.alive(), "Движок голоса закрылся сразу после запуска");
            ensure!(start.elapsed() < Duration::from_secs(20), "Движок голоса не отвечает");
            thread::sleep(Duration::from_millis(50));
        }
        Ok(engine)
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.process.child.try_wait(), Ok(None))
    }

    pub fn hear(&self, samples: &[i16]) -> Result<String> {
        let file = multipart::Part::bytes(wav(samples, ear::RATE)).file_name("voice.wav");
        let form = multipart::Form::new().text("model", "ears").part("file", file);
        let request = self.client.post(format!("{}/v1/audio/transcriptions", self.url));
        let answer: Value = request.multipart(form).send()?.json()?;
        match answer["text"].as_str() {
            Some(text) => Ok(text.trim().to_owned()),
            None => bail!("Речь не распозналась: {}", answer["error"]["message"]),
        }
    }

    pub fn say(&self, text: &str, voice: &str) -> Result<Sound> {
        let body = json!({"model":"mouth","input":text,"options":{"voice_id":voice}});
        let request = self.client.post(format!("{}/v1/audio/speech", self.url));
        let answer = request.json(&body).send()?;
        let ok = answer.status().is_success();
        let bytes = answer.bytes()?;
        ensure!(ok, "Не получилось озвучить: {}", String::from_utf8_lossy(&bytes));
        unwav(&bytes).context("Движок голоса вернул не звук")
    }
}

fn wav(samples: &[i16], rate: u32) -> Vec<u8> {
    let size = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + samples.len() * 2);
    out.extend(b"RIFF");
    out.extend((36 + size).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend([1u16, 1].map(u16::to_le_bytes).concat());
    out.extend([rate, rate * 2].map(u32::to_le_bytes).concat());
    out.extend([2u16, 16].map(u16::to_le_bytes).concat());
    out.extend(b"data");
    out.extend(size.to_le_bytes());
    out.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    out
}

fn unwav(bytes: &[u8]) -> Option<Sound> {
    let number = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    if bytes.get(..4)? != b"RIFF" || bytes.get(8..12)? != b"WAVE" {
        return None;
    }
    let (mut at, mut rate) = (12, 0);
    loop {
        let size = number(at + 4)? as usize;
        match bytes.get(at..at + 4)? {
            b"fmt " => {
                if number(at + 8)? != 0x0001_0001 || bytes.get(at + 22..at + 24)? != [16, 0] {
                    return None;
                }
                rate = number(at + 12)?;
            }
            b"data" => {
                let data = &bytes[at + 8..bytes.len().min(at + 8 + size)];
                let samples =
                    data.as_chunks().0.iter().map(|b| i16::from_le_bytes(*b)).collect();
                return (rate > 0).then_some(Sound { samples, rate });
            }
            _ => (),
        }
        at += 8 + size + size % 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_survives_a_round_trip() {
        let samples = [0, 1, -1, i16::MAX, i16::MIN];
        let sound = unwav(&wav(&samples, 24_000)).unwrap();
        assert_eq!((sound.samples.as_slice(), sound.rate), (&samples[..], 24_000));
        assert!(unwav(b"RIFF").is_none());
        assert!(unwav(&[b"RIFF____WAVEfmt ".as_slice(), &[255; 40]].concat()).is_none());
    }

    #[test]
    fn half_a_download_is_not_installed() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(EXE), b"MZ").unwrap();
        for asset in [EARS, MOUTH] {
            assert!(!installed(&dir));
            File::create(dir.join(asset.name)).unwrap().set_len(asset.bytes).unwrap();
        }
        assert!(installed(&dir));
        fs::remove_dir_all(dir).unwrap();
    }
}
