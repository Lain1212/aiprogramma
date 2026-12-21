//! Pinned native MCP runtime. All I/O and process probes run on the adapter worker.
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File},
    io::{Cursor, Read, Write},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{Foundation::TRUST_E_NOSIGNATURE, Security::WinTrust::*};

pub const VERSION: &str = "0.33.1";
const EXE: &str = "qwen-cua-driver.exe";
const OWNER: &str = ".localpc-install";
const OWNERSHIP: &[u8] = b"LocalPC Agent / Qwen native desktop runtime v1\n";
const NOTICES: &str = "THIRD_PARTY.txt";
const NOTICE_TEXT: &str = concat!(
    include_str!("../../third_party/qwen/NOTICE"),
    "\n",
    include_str!("../../third_party/qwen/LICENSE"),
    "\n",
    include_str!("../../third_party/qwen/LICENSE-CUA.txt"),
);

#[derive(Deserialize)]
struct Release {
    version: String,
    archive_bytes: u64,
    archive_sha256: String,
    exe_bytes: u64,
    exe_sha256: String,
    unsigned: bool,
}

impl Release {
    fn pinned() -> Result<Self> {
        // Never load the trust manifest from a writable runtime directory.
        let release: Self =
            serde_json::from_str(include_str!("../../third_party/qwen/release.json"))?;
        ensure!(
            release.version == VERSION,
            "Версия CUA не совпала с манифестом"
        );
        Ok(release)
    }

    fn filename(&self) -> String {
        format!("cua-driver-rs-{}-windows-x86_64-binary.zip", self.version)
    }

    fn archive(&self, source: impl Read) -> Result<Vec<u8>> {
        let mut bytes = Vec::with_capacity(self.archive_bytes as usize);
        source
            .take(self.archive_bytes + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 == self.archive_bytes,
            "Неверный размер архива CUA"
        );
        ensure!(
            format!("{:x}", Sha256::digest(&bytes)) == self.archive_sha256,
            "Не совпала SHA-256 архива CUA"
        );
        Ok(bytes)
    }

    fn download(&self) -> Result<Vec<u8>> {
        let url = format!(
            "https://github.com/QwenLM/open-computer-use/releases/download/cua-driver-rs-v{VERSION}/{}",
            self.filename()
        );
        let response = reqwest::blocking::Client::builder()
            .https_only(true)
            .user_agent(concat!("LocalPC-Agent/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(180))
            .build()?
            .get(url)
            .send()
            .and_then(reqwest::blocking::Response::error_for_status)
            .context("Не удалось скачать драйвер Qwen с GitHub")?;
        self.archive(response)
    }

    fn extract(&self, bytes: &[u8], dest: &mut File) -> Result<()> {
        // Never extract user-selected paths, DLLs, or the optional UIAccess worker.
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).context("Архив CUA повреждён")?;
        let entry = zip
            .by_name(EXE)
            .context("В архиве отсутствует qwen-cua-driver.exe")?;
        ensure!(
            entry.is_file() && entry.size() == self.exe_bytes,
            "Неверный размер драйвера"
        );
        ensure!(
            std::io::copy(&mut entry.take(self.exe_bytes + 1), dest)? == self.exe_bytes,
            "Неполный файл драйвера CUA"
        );
        Ok(())
    }

    fn verify(&self, exe: &Path) -> Result<()> {
        plain_file(exe)?;
        // Deny writes/removal until the version probe returns.
        let mut file = File::options().read(true).share_mode(1).open(exe)?;
        ensure!(
            file.metadata()?.len() == self.exe_bytes,
            "Неверный размер драйвера CUA"
        );
        let mut digest = Sha256::new();
        std::io::copy(&mut file, &mut digest)?;
        ensure!(
            format!("{:x}", digest.finalize()) == self.exe_sha256,
            "Не совпала SHA-256 драйвера CUA"
        );
        verify_signature(exe, self.unsigned)?;
        probe_version(exe)
    }
}

fn verify_signature(path: &Path, unsigned_pin: bool) -> Result<()> {
    let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: wide.as_ptr(),
        ..Default::default()
    };
    let mut trust = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut file },
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL,
        dwStateAction: WTD_STATEACTION_IGNORE,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: the UTF-16 path and both input structs outlive the synchronous call.
    let result =
        unsafe { WinVerifyTrust(std::ptr::null_mut(), &mut action, (&raw mut trust).cast()) };
    // Only the known unsigned release may lack a signature, never an invalid signature.
    ensure!(
        result == 0 || (unsigned_pin && result == TRUST_E_NOSIGNATURE),
        "Не удалось проверить Authenticode драйвера ({result:#x})"
    );
    Ok(())
}

fn validate_version(stdout: &[u8]) -> Result<()> {
    ensure!(
        String::from_utf8_lossy(stdout).trim() == format!("qwen-cua-driver {VERSION}"),
        "Нужен драйвер qwen-cua-driver {VERSION}"
    );
    Ok(())
}

fn probe_version(exe: &Path) -> Result<()> {
    let mut child = Command::new(exe)
        .arg("--version")
        .current_dir(exe.parent().context("Нет папки драйвера")?)
        .env("CUA_DRIVER_RS_TELEMETRY_ENABLED", "false")
        .env("CUA_DRIVER_RS_UPDATE_CHECK", "false")
        .env_remove("CUA_DRIVER_USE_UIACCESS")
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("Не удалось проверить версию драйвера CUA")?;
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                ensure!(status.success(), "Драйвер CUA завершился с кодом {status}");
                let mut bytes = Vec::new();
                child
                    .stdout
                    .take()
                    .context("Нет ответа CUA")?
                    .take(256)
                    .read_to_end(&mut bytes)?;
                return validate_version(&bytes);
            }
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(25)),
            other => {
                let _ = child.kill();
                let _ = child.wait();
                other?;
                bail!("Драйвер CUA не ответил на --version");
            }
        }
    }
}

fn plain_file(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.is_file() && meta.file_attributes() & 0x400 == 0, // FILE_ATTRIBUTE_REPARSE_POINT
        "Ожидался обычный файл {}",
        path.display()
    );
    Ok(())
}

fn runtime_dir(local: &Path, create: bool) -> Result<PathBuf> {
    ensure!(
        local.is_absolute(),
        "LOCALAPPDATA должен быть абсолютным путём"
    );
    let mut dir = local.to_owned();
    for component in ["LocalPC-Agent", "ComputerUse", "qwen"] {
        dir.push(component);
        if create && !dir.try_exists()? {
            fs::create_dir(&dir)?;
        }
        let meta = fs::symlink_metadata(&dir).context("Компоненты Computer Use не установлены")?;
        ensure!(
            meta.is_dir() && meta.file_attributes() & 0x400 == 0,
            "Нельзя использовать перенаправленную папку {}",
            dir.display()
        );
    }
    Ok(dir)
}

fn managed_payload(name: &std::ffi::OsStr) -> bool {
    name == EXE
        || name == NOTICES
        || name
            .to_str()
            .and_then(|s| s.strip_prefix(".partial-"))
            .and_then(|s| s.strip_suffix(".exe").or_else(|| s.strip_suffix(".txt")))
            .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
}

fn lock(dir: &Path, create: bool) -> Result<File> {
    let owner = dir.join(OWNER);
    if create && !owner.try_exists()? {
        ensure!(
            fs::read_dir(dir)?.next().is_none(),
            "Папка драйвера уже занята"
        );
        File::create_new(&owner)?.write_all(OWNERSHIP)?;
    }
    plain_file(&owner)?;
    let mut file = File::options()
        .read(true)
        .share_mode(0)
        .open(owner)
        .context("Установка CUA уже занята")?;
    let mut marker = Vec::new();
    (&mut file).take(128).read_to_end(&mut marker)?;
    ensure!(
        marker == OWNERSHIP,
        "Эта установка не принадлежит LocalPC Agent"
    );
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        // Reject foreign DLLs next to the executable, including during the probe.
        if name != OWNER {
            ensure!(managed_payload(&name), "В папке CUA посторонние файлы");
            plain_file(&entry.path())?;
        }
    }
    Ok(file)
}

fn detect(local: &Path) -> Result<PathBuf> {
    let dir = runtime_dir(local, false)?;
    let _lock = lock(&dir, false)?;
    let exe = dir.join(EXE);
    let notices = dir.join(NOTICES);
    ensure!(
        fs::metadata(&notices)?.len() == NOTICE_TEXT.len() as u64
            && fs::read(&notices)? == NOTICE_TEXT.as_bytes(),
        "Повреждены лицензии CUA"
    );
    Release::pinned()?.verify(&exe)?;
    Ok(exe)
}

fn install(
    local: &Path,
    bundle: Option<&Path>,
    download: impl FnOnce(&Release) -> Result<Vec<u8>>,
) -> Result<PathBuf> {
    let release = Release::pinned()?;
    let dir = runtime_dir(local, true)?;
    let _lock = lock(&dir, true)?;
    let bytes = match bundle.filter(|p| p.is_file()) {
        Some(path) => release.archive(File::open(path)?).or_else(|e| {
            download(&release).with_context(|| {
                format!("Локальный архив CUA повреждён ({e}), загрузка не удалась")
            })
        })?,
        None => download(&release)?,
    };

    let exe = dir.join(EXE);
    let candidate = dir.join(format!(".partial-{}.exe", uuid::Uuid::new_v4()));
    let mut file = File::create_new(&candidate)?;
    let result = (|| -> Result<()> {
        release.extract(&bytes, &mut file)?;
        file.sync_all()?;
        drop(file);
        release.verify(&candidate)?;
        // Rename also protects against following a hard link to an unrelated file.
        let notices = dir.join(NOTICES);
        let temp = dir.join(format!(".partial-{}.txt", uuid::Uuid::new_v4()));
        File::create_new(&temp)?.write_all(NOTICE_TEXT.as_bytes())?;
        if let Err(e) = fs::rename(&temp, &notices) {
            let _ = fs::remove_file(temp);
            return Err(e.into());
        }
        fs::rename(&candidate, &exe).context("Остановите драйвер перед заменой")?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(candidate);
    }
    result?;
    Ok(exe)
}

fn local_app_data() -> Result<PathBuf> {
    ensure!(
        cfg!(target_arch = "x86_64"),
        "Пакет Computer Use рассчитан на Windows x64"
    );
    Ok(PathBuf::from(
        env::var_os("LOCALAPPDATA").context("Не задан LOCALAPPDATA")?,
    ))
}

pub fn installed() -> Result<PathBuf> {
    detect(&local_app_data()?)
}

pub fn ensure() -> Result<PathBuf> {
    installed().or_else(|_| repair())
}

/// Offline first. The portable ZIP sits next to the existing llama.cpp Runtime.
pub fn repair() -> Result<PathBuf> {
    let bundle = env::current_exe()?
        .with_file_name("Runtime")
        .join("ComputerUse")
        .join(Release::pinned()?.filename());
    install(&local_app_data()?, Some(&bundle), Release::download)
}

/// Explicit network refresh. Never execute an unreviewed newer release.
pub fn update() -> Result<PathBuf> {
    install(&local_app_data()?, None, Release::download)
}

/// Only called on explicit confirmation, after the MCP child has stopped.
pub fn uninstall() -> Result<()> {
    uninstall_at(&local_app_data()?)
}

fn uninstall_at(local: &Path) -> Result<()> {
    let dir = runtime_dir(local, false)?;
    let owner = lock(&dir, false)?;
    for item in fs::read_dir(&dir)? {
        let item = item?;
        if managed_payload(&item.file_name()) {
            let path = item.path();
            plain_file(&path)?;
            fs::remove_file(&path).context("Закройте процессы CUA перед удалением")?;
        }
    }
    drop(owner);
    fs::remove_file(dir.join(OWNER))?;
    fs::remove_dir(dir)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sandbox() -> Result<PathBuf> {
        let path = env::temp_dir().join(format!("CUA тест {}", uuid::Uuid::new_v4()));
        fs::create_dir(&path)?;
        Ok(path)
    }

    #[test]
    fn rejects_wrong_versions() {
        assert!(validate_version(b"qwen-cua-driver 0.33.1\r\n").is_ok());
        for value in ["qwen-cua-driver 0.33.10", "0.33.1", "other 0.33.1", ""] {
            assert!(validate_version(value.as_bytes()).is_err());
        }
    }

    #[test]
    fn rejects_bad_digest_truncation_or_corrupt_zip() -> Result<()> {
        let mut release = Release::pinned()?;
        let bytes = b"invalid ZIP";
        release.archive_bytes = bytes.len() as u64;
        assert!(
            release
                .archive(&bytes[..])
                .unwrap_err()
                .to_string()
                .contains("SHA-256")
        );
        release.archive_sha256 = format!("{:x}", Sha256::digest(bytes));
        assert!(release.archive(&bytes[1..]).is_err());
        assert!(release.archive(&b"invalid ZIP!"[..]).is_err());
        let input = release.archive(&bytes[..])?;
        let mut output = File::create_new(sandbox()?.join("archive-test"))?;
        assert!(release.extract(&input, &mut output).is_err());
        assert_eq!(output.metadata()?.len(), 0);
        Ok(())
    }

    #[test]
    fn interrupted_download_does_not_publish_or_execute_a_driver() -> Result<()> {
        let local = sandbox()?;
        assert!(detect(&local).is_err());
        let partial = local.join("bad.zip");
        fs::write(&partial, b"partial")?;
        let err = install(&local, Some(&partial), |_| bail!("network unavailable")).unwrap_err();
        assert!(format!("{err:#}").contains("network unavailable"));
        assert!(!runtime_dir(&local, false)?.join(EXE).exists());
        assert!(detect(&local).is_err());
        Ok(())
    }

    #[test]
    fn refuses_foreign_files_and_concurrent_changes() -> Result<()> {
        let local = sandbox()?;
        let dir = runtime_dir(&local, true)?;
        let owner = lock(&dir, true)?;
        assert!(lock(&dir, false).is_err());
        drop(owner);
        let other = dir.join("other.dll");
        fs::write(&other, b"foreign")?;
        assert!(uninstall_at(&local).is_err());
        assert!(lock(&dir, true).is_err());
        assert_eq!(fs::read(other)?, b"foreign");
        assert!(!managed_payload(std::ffi::OsStr::new(
            ".partial-my-data.txt"
        )));
        Ok(())
    }

    #[test]
    #[ignore = "Downloads the official Windows x64 release into a new isolated directory"]
    fn download_install_from_official_release() -> Result<()> {
        let local = sandbox()?;
        let exe = install(&local, None, Release::download)?;
        assert_eq!(detect(&local)?, exe);
        Ok(())
    }

    #[test]
    #[ignore = "Set TEST_CUA_ZIP to the official 0.33.1 Windows x64 archive"]
    fn native_runtime_install_repair() -> Result<()> {
        let local = sandbox()?;
        let archive = PathBuf::from(env::var("TEST_CUA_ZIP")?);
        let offline = || install(&local, Some(&archive), |_| bail!("unexpected download"));
        let path = offline()?;
        assert_eq!(detect(&local)?, path);
        assert_eq!(offline()?, path);
        assert!(install(&local, None, |_| bail!("connection lost")).is_err());
        assert_eq!(detect(&local)?, path);
        // Tamper only with this test's own copy, leaving the original ZIP intact.
        File::options().write(true).open(&path)?.write_all(b"!!")?;
        assert!(detect(&local).unwrap_err().to_string().contains("SHA-256"));
        offline()?;
        assert_eq!(detect(&local)?, path);
        Ok(())
    }
}
