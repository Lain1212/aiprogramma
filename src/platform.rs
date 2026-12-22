use anyhow::{Context, Result};
use std::{
    fs::{File, Metadata, OpenOptions},
    io,
    path::{Path, PathBuf},
    process::{Child, Command},
};

pub const MUTED: i32 = 29_117;

#[derive(Clone, Debug)]
pub struct Drive {
    pub root: PathBuf,
    pub free: u64,
}

pub struct Process {
    pub child: Child,
    #[cfg(windows)]
    job: Option<std::os::windows::io::OwnedHandle>,
}

impl Drop for Process {
    fn drop(&mut self) {
        self.kill_tree();
        let _ = self.child.wait();
    }
}

/// Сколько в процессоре быстрых ядер, если есть и медленные.
pub fn fast_cores() -> Option<usize> {
    fastest(&imp::cores())
}

// Запись Windows о ядре: вид (4 байта), длина записи (4 байта), признаки, класс скорости.
fn fastest(mut records: &[u8]) -> Option<usize> {
    let mut classes = Vec::new();
    while let [_, _, _, _, a, b, c, d, _, class, ..] = *records {
        classes.push(class);
        let length = u32::from_ne_bytes([a, b, c, d]) as usize;
        records = records.get(length.max(10)..).unwrap_or_default();
    }
    let best = classes.iter().max()?;
    let fast = classes.iter().filter(|class| *class == best).count();
    (fast < classes.len()).then_some(fast)
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    };
    use windows_sys::Win32::{
        Storage::{
            FileSystem::{
                FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_SHARE_READ,
                GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, MOVEFILE_WRITE_THROUGH,
                MoveFileExW, SetFileAttributesW,
            },
            Packaging::Appx::GetPackagesByPackageFamily,
        },
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
            JobObjects::*,
            SystemInformation::{
                GetLogicalProcessorInformationEx, RelationProcessorCore,
            },
            Threading::{
                CREATE_NO_WINDOW, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
                PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
                ProcessPowerThrottling, SetProcessInformation,
            },
        },
        UI::{
            Shell::{
                SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
            },
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    };

    impl Process {
        pub fn spawn(cmd: &mut Command) -> Result<Self> {
            let child = cmd.creation_flags(CREATE_NO_WINDOW).spawn()?;
            let mut process = Self { child, job: None };
            // SAFETY: безымянный объект задания, владелец один.
            let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if raw.is_null() {
                return Err(io::Error::last_os_error().into());
            }
            let job = unsafe { OwnedHandle::from_raw_handle(raw) };
            limit(&job, true)?;
            // SAFETY: оба дескриптора живы на время вызова.
            if unsafe { AssignProcessToJobObject(job.as_raw_handle(), process.child.as_raw_handle()) }
                == 0
            {
                return Err(io::Error::last_os_error())
                    .context("Windows не разрешила контролировать процесс");
            }
            process.job = Some(job);
            Ok(process)
        }

        /// Без этого Windows замедляет программу, как только окно приложения свернули или закрыли другим.
        pub fn full_speed(&self) {
            let state = PROCESS_POWER_THROTTLING_STATE {
                Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
                ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
                StateMask: 0,
            };
            // SAFETY: дескриптор жив, размер и класс структуры соответствуют друг другу.
            unsafe {
                SetProcessInformation(
                    self.child.as_raw_handle(),
                    ProcessPowerThrottling,
                    (&raw const state).cast(),
                    size_of_val(&state) as u32,
                );
            }
        }

        pub fn kill_tree(&mut self) {
            self.job = None;
            let _ = self.child.kill();
        }

        pub fn release(&mut self) {
            if let Some(job) = self.job.take() {
                let _ = limit(&job, false);
            }
        }
    }

    pub fn cores() -> Vec<u8> {
        let mut size = 0;
        let mut ask = |buffer: *mut u64| {
            // SAFETY: без буфера функция сообщает размер, с буфером пишет не больше этого размера.
            unsafe { GetLogicalProcessorInformationEx(RelationProcessorCore, buffer.cast(), &mut size) };
            size as usize
        };
        let mut buffer = vec![0u64; ask(std::ptr::null_mut()).div_ceil(8)];
        let written = ask(buffer.as_mut_ptr());
        let mut bytes: Vec<u8> = buffer.into_iter().flat_map(u64::to_ne_bytes).collect();
        bytes.truncate(written);
        bytes
    }

    fn limit(job: &OwnedHandle, kill: bool) -> Result<()> {
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        if kill {
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        }
        // SAFETY: размер и класс структуры соответствуют друг другу.
        if unsafe {
            SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                size_of_val(&info) as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        Ok(())
    }

    pub fn is_link(meta: &Metadata) -> bool {
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }

    pub fn deny_writers(options: &mut OpenOptions) -> &mut OpenOptions {
        options.share_mode(FILE_SHARE_READ)
    }

    fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
        text.encode_wide().chain([0]).collect()
    }

    pub fn publish_new(from: &Path, to: &Path) -> io::Result<()> {
        let (from, to) = (wide(from.as_os_str()), wide(to.as_os_str()));
        // SAFETY: строки завершены нулём и живут до конца вызова.
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn shell(script: &str) -> Command {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        let mut cmd = Command::new(
            Path::new(&root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
        );
        cmd.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command"]);
        // PowerShell 5: вывод и файлы без этого в старой кодировке, а код ошибки программы всегда 1.
        cmd.arg(format!(
            "[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false);$OutputEncoding=[Console]::OutputEncoding;$ProgressPreference='SilentlyContinue';\
             foreach($c in 'Get-Content','Set-Content','Add-Content','Out-File','Select-String','Import-Csv','Export-Csv'){{$PSDefaultParameterValues[$c+':Encoding']='UTF8'}}\n\
             {script}\n\
             if($?){{exit 0}}elseif($LASTEXITCODE){{exit $LASTEXITCODE}}else{{exit {MUTED}}}"
        ));
        cmd
    }

    pub fn hide(path: &Path) {
        // SAFETY: строка завершена нулём. Неудача ничему не мешает.
        unsafe { SetFileAttributesW(wide(path.as_os_str()).as_ptr(), FILE_ATTRIBUTE_HIDDEN) };
    }

    pub fn open_path(path: &Path) -> Result<()> {
        let root = std::env::var_os("SystemRoot").context("Нет SystemRoot")?;
        let app = if path.is_dir() { "explorer.exe" } else { r"System32\notepad.exe" };
        Command::new(Path::new(&root).join(app)).arg(path).spawn()?;
        Ok(())
    }

    pub fn open_picture(path: &Path) -> Result<()> {
        // Без «Фото» Windows на такую ссылку предложила бы поискать программу.
        if installed("Microsoft.Windows.Photos_8wekyb3d8bbwe")
            && let Some(text) = path.to_str()
        {
            let mut link = String::from("ms-photos:viewer?fileName=");
            for byte in text.bytes() {
                match byte {
                    b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => {
                        link.push(byte as char)
                    }
                    _ => link.push_str(&format!("%{byte:02X}")),
                }
            }
            if start(link.as_ref()) {
                return Ok(());
            }
        }
        anyhow::ensure!(start(path.as_os_str()), "Не удалось открыть {}", path.display());
        Ok(())
    }

    fn installed(family: &str) -> bool {
        let family = wide(family.as_ref());
        let (mut count, mut length) = (0, 0);
        // SAFETY: строка завершена нулём, без буферов функция только считает пакеты.
        unsafe {
            GetPackagesByPackageFamily(
                family.as_ptr(),
                &mut count,
                std::ptr::null_mut(),
                &mut length,
                std::ptr::null_mut(),
            )
        };
        count > 0
    }

    fn start(what: &std::ffi::OsStr) -> bool {
        let (what, open) = (wide(what), wide("open".as_ref()));
        // SAFETY: нулевая структура допустима, строки живут до конца вызова, COM закрывается после удачной подготовки.
        unsafe {
            let ready = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) >= 0;
            let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
            info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
            info.fMask = SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
            info.lpVerb = open.as_ptr();
            info.lpFile = what.as_ptr();
            info.nShow = SW_SHOWNORMAL;
            let started = ShellExecuteExW(&mut info) != 0;
            if ready {
                CoUninitialize();
            }
            started
        }
    }

    pub fn drives() -> Vec<Drive> {
        const FIXED: u32 = 3;
        // SAFETY: функция без параметров.
        let mask = unsafe { GetLogicalDrives() };
        (0..26)
            .filter(|i| mask & (1 << i) != 0)
            .filter_map(|i| {
                let root = format!("{}:\\", (b'A' + i) as char);
                let name = wide(root.as_ref());
                let mut free = 0;
                // SAFETY: строка завершена нулём, размер пишется в свою переменную.
                let ready = unsafe {
                    GetDriveTypeW(name.as_ptr()) == FIXED
                        && GetDiskFreeSpaceExW(
                            name.as_ptr(),
                            &mut free,
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                        ) != 0
                };
                ready.then(|| Drive { root: root.into(), free })
            })
            .collect()
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    use std::os::unix::process::CommandExt;

    impl Process {
        pub fn spawn(cmd: &mut Command) -> Result<Self> {
            Ok(Self { child: cmd.process_group(0).spawn()? })
        }
        pub fn full_speed(&self) {}
        pub fn kill_tree(&mut self) {
            if matches!(self.child.try_wait(), Ok(None)) {
                let _ = Command::new("/bin/kill")
                    .args(["-9", &format!("-{}", self.child.id())])
                    .status();
            }
        }
        pub fn release(&mut self) {}
    }

    pub fn cores() -> Vec<u8> {
        Vec::new()
    }
    pub fn is_link(meta: &Metadata) -> bool {
        meta.is_symlink()
    }
    pub fn deny_writers(options: &mut OpenOptions) -> &mut OpenOptions {
        options
    }
    pub fn publish_new(from: &Path, to: &Path) -> io::Result<()> {
        std::fs::hard_link(from, to)?;
        std::fs::remove_file(from)
    }
    pub fn shell(script: &str) -> Command {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", script]);
        cmd
    }
    pub fn hide(_: &Path) {}
    pub fn open_path(path: &Path) -> Result<()> {
        Command::new("open").arg(path).spawn().context("open")?;
        Ok(())
    }
    pub fn open_picture(path: &Path) -> Result<()> {
        open_path(path)
    }
    pub fn drives() -> Vec<Drive> {
        Vec::new()
    }
}

pub use imp::*;

pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    use io::Write;
    let dir = path.parent().context("Нет папки назначения")?;
    let tmp = dir.join(format!(".{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| -> io::Result<()> {
        let mut file = File::create_new(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result.with_context(|| format!("Не удалось записать {}", path.display()))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn only_a_mixed_processor_has_fast_cores() {
        let cores = |classes: &[u8]| {
            let record = |class: &u8| {
                let mut record = [0; 48];
                record[4..8].copy_from_slice(&48u32.to_ne_bytes());
                record[9] = *class;
                record
            };
            classes.iter().flat_map(record).collect::<Vec<u8>>()
        };
        assert_eq!(fastest(&cores(&[1, 1, 0, 0, 0, 0])), Some(2));
        assert_eq!(fastest(&cores(&[0, 0, 0, 0])), None);
        assert_eq!((fastest(&[]), fastest(&cores(&[1, 0])[..70])), (None, Some(1)));
        assert_eq!(cfg!(windows), !imp::cores().is_empty());
    }

    #[test]
    fn the_system_drive_is_listed_with_free_space() {
        let drives = drives();
        let system = std::env::var("SystemDrive").unwrap() + "\\";
        assert!(drives.iter().any(|d| d.root == Path::new(&system) && d.free > 0), "{drives:?}");
    }

    #[test]
    #[ignore = "открывает настоящее окно"]
    fn live_picture_opens() {
        let dir = std::env::temp_dir().join("Мои картинки & снимки #1");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("снимок 100%.png");
        image::RgbaImage::from_pixel(400, 300, image::Rgba([255, 140, 0, 255])).save(&path).unwrap();
        open_picture(&path).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(8));
    }
}
