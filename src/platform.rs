use anyhow::{Context, Result};
use std::{
    ffi::OsString,
    fs::{File, Metadata, OpenOptions},
    io::{self, PipeReader, PipeWriter},
    path::{Path, PathBuf},
    process::{Child, Command},
    time::Duration,
};

pub const MUTED: i32 = 29_117;

#[derive(Clone, Debug)]
pub struct Drive {
    pub root: PathBuf,
    pub free: u64,
}

#[derive(Clone, Copy, Debug)]
pub enum Folder {
    Desktop,
    Downloads,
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
    use base64::{Engine, engine::general_purpose::STANDARD};
    use std::os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    };
    use windows_sys::Win32::{
        Foundation::{FILETIME, HANDLE_FLAG_INHERIT, SetHandleInformation, WAIT_OBJECT_0},
        Storage::FileSystem::{
            FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_SHARE_READ,
            GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, MOVEFILE_WRITE_THROUGH,
            MoveFileExW, SetFileAttributesW,
        },
        System::{
            Com::CoTaskMemFree,
            JobObjects::*,
            Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW},
            SystemInformation::{GetLogicalProcessorInformationEx, RelationProcessorCore},
            Threading::*,
        },
        UI::Shell::{FOLDERID_Desktop, FOLDERID_Downloads, SHGetKnownFolderPath},
    };

    impl Process {
        pub fn spawn(cmd: &mut Command) -> Result<Self> {
            let child = cmd.creation_flags(CREATE_NO_WINDOW).spawn()?;
            let mut process = Self { child, job: None };
            let job = job(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)?;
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

        /// Сколько времени процессора программа уже потратила.
        pub fn spent(&self) -> Option<Duration> {
            let mut times = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
            let [created, ended, kernel, user] = &mut times;
            // SAFETY: дескриптор жив, все четыре структуры доступны для записи.
            let known = unsafe {
                GetProcessTimes(self.child.as_raw_handle(), created, ended, kernel, user)
            };
            let hundreds = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) + u64::from(t.dwLowDateTime);
            (known != 0).then(|| Duration::from_nanos((hundreds(times[2]) + hundreds(times[3])) * 100))
        }

        pub fn kill_tree(&mut self) {
            self.job = None;
            let _ = self.child.kill();
        }

        pub fn release(&mut self) {
            if let Some(job) = self.job.take() {
                let _ = limit(&job, 0);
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

    pub struct Program {
        pub id: u32,
        process: OwnedHandle,
        _job: OwnedHandle,
    }

    impl Program {
        pub fn start(
            exe: &Path,
            args: impl FnOnce(usize, usize) -> Vec<OsString>,
        ) -> Result<(Self, PipeWriter, PipeReader)> {
            let (their_input, input) = io::pipe()?;
            let (output, their_output) = io::pipe()?;
            let ends = [their_input.as_raw_handle(), their_output.as_raw_handle()];
            // Программы, которые откроет сам браузер, не должны закрываться вместе с ним.
            let job = job(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK)?;
            let jobs = [job.as_raw_handle()];
            let mut line = Vec::new();
            quote(exe.as_os_str(), &mut line);
            for arg in args(ends[0] as usize, ends[1] as usize) {
                line.push(b' '.into());
                quote(&arg, &mut line);
            }
            line.push(0);
            let (path, folder) = (wide(exe.as_os_str()), wide(exe.parent().unwrap_or(exe).as_os_str()));
            let mut created = PROCESS_INFORMATION::default();
            let mut size = 0;
            // SAFETY: первый вызов только узнаёт размер, список живёт в своём буфере до удаления, строки завершены нулём.
            // Каналы наследуются лишь на время запуска и достаются только этому процессу.
            unsafe {
                InitializeProcThreadAttributeList(std::ptr::null_mut(), 2, 0, &mut size);
                let mut buffer = vec![0_usize; size.div_ceil(size_of::<usize>())];
                let list = buffer.as_mut_ptr().cast();
                if InitializeProcThreadAttributeList(list, 2, 0, &mut size) == 0 {
                    return Err(io::Error::last_os_error().into());
                }
                let set = |name: u32, handles: &[std::os::windows::io::RawHandle]| {
                    UpdateProcThreadAttribute(
                        list,
                        0,
                        name as usize,
                        handles.as_ptr().cast(),
                        size_of_val(handles),
                        std::ptr::null_mut(),
                        std::ptr::null(),
                    ) != 0
                };
                let mut start = STARTUPINFOEXW::default();
                start.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
                start.lpAttributeList = list;
                let started = set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &ends)
                    && set(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs)
                    && ends.iter().all(|end| {
                        SetHandleInformation(*end, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) != 0
                    })
                    && CreateProcessW(
                        path.as_ptr(),
                        line.as_mut_ptr(),
                        std::ptr::null(),
                        std::ptr::null(),
                        1,
                        EXTENDED_STARTUPINFO_PRESENT,
                        std::ptr::null(),
                        folder.as_ptr(),
                        (&raw const start).cast(),
                        &mut created,
                    ) != 0;
                let error = io::Error::last_os_error();
                DeleteProcThreadAttributeList(list);
                if !started {
                    return Err(error).with_context(|| format!("Не удалось запустить {}", exe.display()));
                }
                drop(OwnedHandle::from_raw_handle(created.hThread));
                let process = OwnedHandle::from_raw_handle(created.hProcess);
                Ok((Self { id: created.dwProcessId, process, _job: job }, input, output))
            }
        }

        pub fn ended(&self, wait: Duration) -> bool {
            // SAFETY: дескриптор процесса принадлежит этой структуре.
            unsafe { WaitForSingleObject(self.process.as_raw_handle(), wait.as_millis() as u32) == WAIT_OBJECT_0 }
        }
    }

    // Косую черту удваивают только перед кавычкой: так командную строку разбирает сама Windows.
    pub fn quote(arg: &std::ffi::OsStr, line: &mut Vec<u16>) {
        const QUOTE: u16 = b'"' as u16;
        const SLASH: u16 = b'\\' as u16;
        line.push(QUOTE);
        let mut slashes = 0;
        for unit in arg.encode_wide() {
            if unit == QUOTE {
                line.extend(std::iter::repeat_n(SLASH, slashes + 1));
            }
            slashes = if unit == SLASH { slashes + 1 } else { 0 };
            line.push(unit);
        }
        line.extend(std::iter::repeat_n(SLASH, slashes));
        line.push(QUOTE);
    }

    /// Где искать программы. Их могли установить уже после запуска приложения, поэтому спрашиваем и реестр.
    pub fn search_path() -> OsString {
        let own = std::env::var_os("PATH").unwrap_or_default();
        let machine = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";
        let fresh = [(HKEY_LOCAL_MACHINE, machine), (HKEY_CURRENT_USER, "Environment")]
            .into_iter()
            .filter_map(|(root, key)| registered(root, key, "Path"))
            .collect::<Vec<_>>();
        let mut all: Vec<PathBuf> = std::env::split_paths(&own).collect();
        for dir in fresh.iter().flat_map(std::env::split_paths) {
            if !all.contains(&dir) {
                all.push(dir);
            }
        }
        std::env::join_paths(all).unwrap_or(own)
    }

    pub fn app_path(exe: &str) -> Option<PathBuf> {
        let key = format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{exe}");
        [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().find_map(|root| registered(root, &key, ""))
    }

    fn registered(root: HKEY, key: &str, value: &str) -> Option<PathBuf> {
        let (key, value) = (wide(key.as_ref()), wide(value.as_ref()));
        let mut text = vec![0_u16; 32 * 1024];
        let mut bytes = size_of_val(text.as_slice()) as u32;
        // SAFETY: размер буфера передан в байтах, строка в ответе завершена нулём.
        let code = unsafe {
            RegGetValueW(
                root,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                text.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        let end = text.iter().position(|c| *c == 0)?;
        let text = String::from_utf16_lossy(&text[..end]);
        (code == 0 && end > 0).then(|| text.trim_matches('"').into())
    }

    fn job(flags: JOB_OBJECT_LIMIT) -> Result<OwnedHandle> {
        // SAFETY: безымянный объект задания, владелец один.
        let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if raw.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        let job = unsafe { OwnedHandle::from_raw_handle(raw) };
        limit(&job, flags)?;
        Ok(job)
    }

    fn limit(job: &OwnedHandle, flags: JOB_OBJECT_LIMIT) -> Result<()> {
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = flags;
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

    pub fn folder(folder: Folder) -> Option<PathBuf> {
        let id = match folder {
            Folder::Desktop => FOLDERID_Desktop,
            Folder::Downloads => FOLDERID_Downloads,
        };
        let mut text = std::ptr::null_mut();
        // SAFETY: Windows сама выделяет строку, завершённую нулём, и просит освободить её при любом ответе.
        unsafe {
            let code = SHGetKnownFolderPath(&id, 0, std::ptr::null_mut(), &mut text);
            let path = (code == 0).then(|| {
                let length = (0..).take_while(|at| *text.add(*at) != 0).count();
                OsString::from_wide(std::slice::from_raw_parts(text, length)).into()
            });
            CoTaskMemFree(text.cast());
            path
        }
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
        // Код передан без exit: короткую таблицу PowerShell печатает в конце команды, и exit её съедает.
        cmd.arg(format!(
            "[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false);$OutputEncoding=[Console]::OutputEncoding;$ProgressPreference='SilentlyContinue';\
             foreach($c in 'Get-Content','Set-Content','Add-Content','Out-File','Select-String','Import-Csv','Export-Csv'){{$PSDefaultParameterValues[$c+':Encoding']='UTF8'}}\n\
             {script}\n\
             $code=if($?){{0}}elseif($LASTEXITCODE){{$LASTEXITCODE}}else{{{MUTED}}}\n\
             $host.SetShouldExit($code)"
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

    /// Открывает файл или папку так же, как двойной щелчок.
    pub fn show(path: &Path) -> Result<()> {
        use windows_sys::Win32::{
            Foundation::ERROR_NO_ASSOCIATION,
            System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize},
            UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
        };
        let file = wide(path.as_os_str());
        let mut order = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
            lpFile: file.as_ptr(),
            nShow: SW_SHOWNORMAL,
            ..Default::default()
        };
        // SAFETY: строка живёт до возврата, а COM закрывается, только если открылся здесь же.
        let (done, why) = unsafe {
            let com = CoInitializeEx(std::ptr::null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32);
            let done = ShellExecuteExW(&mut order) != 0;
            let why = io::Error::last_os_error();
            if com >= 0 {
                CoUninitialize();
            }
            (done, why)
        };
        anyhow::ensure!(
            done || why.raw_os_error() != Some(ERROR_NO_ASSOCIATION as i32),
            "В Windows не выбрана программа для таких файлов: {}",
            path.display()
        );
        if done { Ok(()) } else { Err(why).with_context(|| format!("Не удалось открыть {}", path.display())) }
    }

    /// Чёткие буквы на экранах с увеличением. Windows запоминает ответ с первым же окном программы.
    pub fn sharpen() {
        use windows_sys::Win32::UI::HiDpi::*;
        // SAFETY: функция только меняет свойство своего процесса.
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    }

    /// Не даёт компьютеру уснуть. Действует, пока жив поток, который это попросил.
    pub fn stay_awake(on: bool) {
        use windows_sys::Win32::System::Power::*;
        let state = if on { ES_CONTINUOUS | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS };
        // SAFETY: функция только меняет состояние потока.
        unsafe { SetThreadExecutionState(state) };
    }

    /// Выключает компьютер или усыпляет его. Программы с несохранённым Windows не закроет, а спросит.
    pub fn power(off: bool) -> Result<()> {
        if off {
            let root = std::env::var_os("SystemRoot").context("Нет SystemRoot")?;
            let mut ask = Command::new(Path::new(&root).join(r"System32\shutdown.exe"));
            let status = ask.args(["/s", "/t", "0"]).creation_flags(CREATE_NO_WINDOW).status()?;
            anyhow::ensure!(status.success(), "Windows не дала выключить компьютер");
            return Ok(());
        }
        // SAFETY: функция без указателей. Возвращается, когда компьютер проснётся.
        let slept = unsafe { windows_sys::Win32::System::Power::SetSuspendState(false, false, false) };
        anyhow::ensure!(slept, "Windows не дала усыпить компьютер");
        Ok(())
    }

    /// Пускает к приложению соседние устройства, если брандмауэр их не пускал.
    /// Windows спросит разрешение администратора.
    pub fn open_door() -> Result<()> {
        let exe = std::env::current_exe()?.display().to_string();
        let exe = super::quoted(&exe);
        // Старые запреты сильнее новых разрешений, поэтому сначала убираем их.
        let work = format!(
            "$e='{exe}'\n\
             netsh advfirewall firewall delete rule name=all dir=in program=\"$e\" | Out-Null\n\
             netsh advfirewall firewall add rule name=\"LocalPC Agent\" dir=in action=allow program=\"$e\" remoteip=localsubnet profile=any\n\
             exit $LASTEXITCODE"
        );
        let bytes: Vec<u8> = work.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let code = STANDARD.encode(bytes);
        let mut ask = shell(&format!(
            "$p=Start-Process powershell -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ArgumentList '-NoProfile','-EncodedCommand','{code}'\n\
             if($p.ExitCode -ne 0){{ cmd /c exit 1 }}"
        ));
        let status = ask.creation_flags(CREATE_NO_WINDOW).status()?;
        anyhow::ensure!(status.success(), "Windows не изменила доступ. В её окне нужно нажать «Да»");
        Ok(())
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
        pub fn spent(&self) -> Option<Duration> {
            None
        }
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
    pub struct Program {
        pub id: u32,
    }

    impl Program {
        pub fn start(
            _: &Path,
            _: impl FnOnce(usize, usize) -> Vec<OsString>,
        ) -> Result<(Self, PipeWriter, PipeReader)> {
            anyhow::bail!("Браузер работает только в Windows")
        }
        pub fn ended(&self, _: Duration) -> bool {
            true
        }
    }

    pub fn search_path() -> OsString {
        std::env::var_os("PATH").unwrap_or_default()
    }

    pub fn app_path(_: &str) -> Option<PathBuf> {
        None
    }

    pub fn folder(_: Folder) -> Option<PathBuf> {
        None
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
    pub fn show(path: &Path) -> Result<()> {
        open_path(path)
    }
    pub fn sharpen() {}
    pub fn stay_awake(_: bool) {}
    pub fn power(_: bool) -> Result<()> {
        anyhow::bail!("Выключать компьютер можно только в Windows")
    }
    pub fn open_door() -> Result<()> {
        anyhow::bail!("Это нужно только в Windows")
    }
    pub fn drives() -> Vec<Drive> {
        Vec::new()
    }
}

pub use imp::*;

/// Текст для кавычек PowerShell. Типографские он считает обычными.
pub fn quoted(text: &str) -> String {
    text.replace(['\'', '‘', '’', '‚', '‛'], "''")
}

/// Переносит файл или папку. Файл — и на другой диск.
pub fn relocate(from: &Path, to: &Path) -> Result<()> {
    if std::fs::rename(from, to).is_err() {
        anyhow::ensure!(from.is_file(), "Не удалось переместить папку. Возможно, она занята");
        std::fs::copy(from, to).context("Не удалось скопировать файл")?;
        std::fs::remove_file(from).context("Файл скопирован, но исходный удалить не удалось")?;
    }
    Ok(())
}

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
    fn arguments_survive_the_command_line() {
        for (arg, expected) in [
            (r"C:\Моя папка\", r#""C:\Моя папка\\""#),
            (r#"a"b"#, r#""a\"b""#),
            (r#"a\"b"#, r#""a\\\"b""#),
            ("", r#""""#),
        ] {
            let mut line = Vec::new();
            quote(arg.as_ref(), &mut line);
            assert_eq!(String::from_utf16_lossy(&line), expected);
        }
    }

    #[test]
    fn a_program_talks_through_its_own_pipes() {
        use std::io::{Read, Write};
        let shell = PathBuf::from(shell("").get_program());
        let (program, mut input, mut output) = Program::start(&shell, |read, write| {
            let script = format!(
                "$t=[Microsoft.Win32.SafeHandles.SafePipeHandle];\
                 $i=[IO.Pipes.AnonymousPipeClientStream]::new('In',$t::new({read},$true));\
                 $o=[IO.Pipes.AnonymousPipeClientStream]::new('Out',$t::new({write},$true));\
                 $o.WriteByte($i.ReadByte()+1)"
            );
            vec!["-NoProfile".into(), "-Command".into(), script.into()]
        })
        .unwrap();
        input.write_all(b"a").unwrap();
        let mut said = String::new();
        output.read_to_string(&mut said).unwrap();
        assert_eq!(said, "b");
        assert!(program.ended(Duration::from_secs(20)));
    }
}
