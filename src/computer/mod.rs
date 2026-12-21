//! The only desktop boundary exposed to the host. One request at a time.
//! No tool strings, executable paths, JavaScript or shell supplied by a model.
mod desktop;
mod driver;
mod runtime;

use anyhow::{Result, bail, ensure};
use desktop::Desktop;
pub use desktop::{DesktopAction, Observation, PROMPT};
use driver::Driver;
pub use runtime::VERSION;
use std::{
    io::Write,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::Duration,
};

#[derive(Debug, Copy, Clone, Default, PartialEq, Eq)]
pub enum Access {
    #[default]
    Off,
    ReadOnly,
    Standard,
    Advanced,
}
impl Access {
    pub fn allows(self, action: &DesktopAction) -> bool {
        match self {
            Self::Off => false,
            Self::ReadOnly => action.read_only(),
            Self::Standard => !action.advanced(),
            Self::Advanced => true,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Выключено",
            Self::ReadOnly => "Только просмотр",
            Self::Standard => "Управление",
            Self::Advanced => "Расширенный доступ",
        }
    }
}

#[derive(Debug, Clone)]
pub enum Job {
    Detect,
    Install,
    Repair,
    Update,
    Remove,
    Connect,
    Restart,
    Test(DesktopAction),
    Action {
        command: DesktopAction,
        approved: bool,
        task: String,
    },
}

impl Job {
    // Only the operation name goes to disk. UIA text, prompts, titles, key
    // names, URLs and screenshots do not belong in the diagnostics log.
    fn label(&self) -> String {
        match self {
            Self::Test(a) | Self::Action { command: a, .. } => serde_json::to_value(a)
                .ok()
                .and_then(|v| v["op"].as_str().map(String::from))
                .unwrap_or_default(),
            _ => format!("{self:?}"),
        }
    }
}

pub struct Event {
    pub result: Result<Option<Observation>, String>,
    pub connected: bool,
    pub installed: bool,
    pub job: Job,
}

struct Request {
    job: Job,
    access: Access,
}

#[derive(Default)]
struct Worker {
    driver: Option<Driver>,
    desktop: Desktop,
    task: String,
    installed: bool,
}
impl Worker {
    fn disconnect(&mut self) {
        self.driver = None;
        self.desktop = Desktop::default();
        self.task.clear();
    }
    fn connected(&mut self) -> bool {
        self.driver.as_mut().is_some_and(Driver::alive)
    }
    fn run(&mut self, req: &Request, stop: &Arc<AtomicBool>) -> Result<Option<Observation>> {
        let access = req.access;
        match &req.job {
            Job::Detect => {
                self.installed = runtime::installed().is_ok();
                return Ok(None);
            }
            Job::Remove => {
                ensure!(access == Access::Off, "Сначала выключите управление");
                self.disconnect();
                runtime::uninstall()?;
                self.installed = false;
                return Ok(None);
            }
            Job::Repair | Job::Update | Job::Install => {
                self.disconnect();
                match req.job {
                    Job::Repair => runtime::repair()?,
                    Job::Update => runtime::update()?,
                    _ => runtime::ensure()?,
                };
                self.installed = true;
                if access == Access::Off {
                    return Ok(None);
                }
            }
            Job::Restart => self.disconnect(),
            Job::Action {
                command, approved, ..
            } => authorize(access, command, *approved)?,
            Job::Test(action) => ensure!(action.read_only(), "Диагностика допускает только чтение"),
            Job::Connect => (),
        }
        ensure!(access != Access::Off, "Управление выключено");
        if !self.connected() {
            self.disconnect();
            let exe = runtime::ensure()?;
            self.installed = true;
            ensure!(!stop.load(Ordering::Acquire), "Остановлено");
            self.driver = Some(Driver::connect(&exe, stop.clone())?);
        }
        let (action, task) = match &req.job {
            Job::Action { command, task, .. } => (command, task.as_str()),
            Job::Test(action) => (action, ""),
            _ => (&DesktopAction::Displays, ""),
        };
        if self.task != task {
            self.desktop = Desktop::default();
            self.task = task.to_owned();
        }
        ensure!(!stop.load(Ordering::Acquire), "Остановлено");
        let d = self
            .driver
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("Потеряно подключение"))?;
        self.desktop.execute(d, action).map(Some)
    }
}

fn authorize(access: Access, action: &DesktopAction, approved: bool) -> Result<()> {
    ensure!(access.allows(action), "Недостаточно прав Computer Use");
    ensure!(
        approved || !(action.needs_confirmation() || action.advanced()),
        "Не подтверждено пользователем"
    );
    Ok(())
}

pub fn log_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(|p| PathBuf::from(p).join("LocalPC-Agent/computer-use.log"))
}

fn log(job: &Job, result: &str) {
    if let Some(path) = log_path()
        && let Some(parent) = path.parent()
        && std::fs::create_dir_all(parent).is_ok()
        && let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
    {
        let _ = writeln!(
            f,
            "{} {} {}",
            chrono::Local::now().to_rfc3339(),
            job.label(),
            result
        );
    }
}

fn serve(rx: Receiver<Request>, tx: Sender<Event>, stop: Arc<AtomicBool>) {
    let mut worker = Worker::default();
    while !stop.load(Ordering::Acquire) {
        let req = match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(req) => req,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if worker.driver.is_some() && !worker.connected() {
                    worker.disconnect();
                    let _ = tx.send(Event {
                        result: Err("Процесс Qwen остановлен".into()),
                        connected: false,
                        installed: worker.installed,
                        job: Job::Detect,
                    });
                }
                continue;
            }
        };
        if stop.load(Ordering::Acquire) {
            break;
        }
        log(&req.job, "start");
        let result = worker.run(&req, &stop).map_err(|e| format!("{e:#}"));
        let cancelled = stop.load(Ordering::Acquire);
        log(
            &req.job,
            if cancelled {
                "cancelled"
            } else {
                match &result {
                    Ok(Some(o)) if !o.verified => "unverified",
                    Ok(_) => "ok",
                    Err(_) => "error",
                }
            },
        );
        if cancelled {
            break;
        }
        if result.is_err() && !worker.connected() {
            worker.disconnect();
            worker.installed = runtime::installed().is_ok();
        }
        if tx
            .send(Event {
                result,
                connected: worker.connected(),
                installed: worker.installed,
                job: req.job,
            })
            .is_err()
        {
            break;
        }
    }
}

// Global shortcut while enabled, including when another application has focus.
// A dedicated message queue can trip the driver's cancellation flag even when
// the UI thread is busy. No keystroke logging or injection.
fn hotkey(stop: Arc<AtomicBool>, registered: Arc<AtomicBool>) {
    use windows_sys::Win32::UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*};
    unsafe {
        if RegisterHotKey(
            std::ptr::null_mut(),
            1,
            MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
            VK_F8.into(),
        ) == 0
        {
            return;
        }
        registered.store(true, Ordering::Release);
        let mut msg = MSG::default();
        while !stop.load(Ordering::Acquire) {
            if PeekMessageW(
                &mut msg,
                std::ptr::null_mut(),
                WM_HOTKEY,
                WM_HOTKEY,
                PM_REMOVE,
            ) != 0
            {
                stop.store(true, Ordering::Release);
                break;
            }
            thread::sleep(Duration::from_millis(15));
        }
        UnregisterHotKey(std::ptr::null_mut(), 1);
        registered.store(false, Ordering::Release);
    }
}

struct Link {
    tx: Sender<Request>,
    rx: Receiver<Event>,
    stop: Arc<AtomicBool>,
    registered: Arc<AtomicBool>,
    worker: thread::JoinHandle<()>,
    shortcut: Option<thread::JoinHandle<()>>,
}

#[derive(Default)]
pub struct ComputerUseAdapter {
    link: Option<Link>,
    pub access: Access,
    pub connected: bool,
    pub installed: Option<bool>,
    pub busy: bool,
}
impl ComputerUseAdapter {
    pub fn submit(&mut self, job: Job) -> Result<()> {
        ensure!(!self.busy, "Уже идёт операция Computer Use");
        if self.link.is_none() {
            let (tx, requests) = mpsc::channel();
            let (events, rx) = mpsc::channel();
            let stop = Arc::<AtomicBool>::default();
            let flag = stop.clone();
            let worker = thread::Builder::new()
                .name("computer-use".into())
                .spawn(move || serve(requests, events, flag))?;
            self.link = Some(Link {
                tx,
                rx,
                stop,
                registered: Arc::default(),
                worker,
                shortcut: None,
            });
        }
        let Some(link) = &mut self.link else {
            bail!("Нет подключения")
        };
        if self.access != Access::Off && link.shortcut.is_none() {
            let (flag, reg) = (link.stop.clone(), link.registered.clone());
            link.shortcut = Some(
                thread::Builder::new()
                    .name("cua-stop".into())
                    .spawn(move || hotkey(flag, reg))?,
            );
        }
        if let Job::Action {
            command, approved, ..
        } = &job
        {
            authorize(self.access, command, *approved)?;
        }
        link.tx
            .send(Request {
                job,
                access: self.access,
            })
            .map_err(|_| anyhow::anyhow!("Процесс управления завершён"))?;
        self.busy = true;
        Ok(())
    }
    pub fn shortcut(&self) -> bool {
        self.link
            .as_ref()
            .is_some_and(|l| l.registered.load(Ordering::Acquire))
    }
    pub fn stopped(&self) -> bool {
        self.link
            .as_ref()
            .is_some_and(|l| l.stop.load(Ordering::Acquire) || l.worker.is_finished())
    }
    pub fn poll(&mut self) -> Option<Event> {
        let event = self.link.as_ref()?.rx.try_recv().ok()?;
        self.busy = false;
        self.connected = event.connected;
        self.installed = Some(event.installed);
        Some(event)
    }
    pub fn stop(&mut self) {
        self.access = Access::Off;
        self.connected = false;
        self.busy = false;
        if let Some(link) = self.link.take() {
            link.stop.store(true, Ordering::Release);
            drop(link.tx);
            if let Some(t) = link.shortcut {
                let _ = t.join();
            }
            // An interrupted install can finish validation and a --version
            // probe, but cannot enter the interactive MCP session.
            if link.worker.is_finished() {
                let _ = link.worker.join();
            }
        }
    }
}
impl Drop for ComputerUseAdapter {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "interactive Windows only, opens Notepad without editing"]
    fn windows_notepad_and_desktop() -> Result<()> {
        let exe = PathBuf::from(std::env::var("TEST_CUA_DRIVER")?);
        let mut d = Driver::connect(&exe, Arc::default())?;
        let mut desktop = Desktop::default();
        let shot = desktop.execute(&mut d, &DesktopAction::Screenshot { window_id: None })?;
        let image = shot.image.unwrap_or_default();
        ensure!(image.len() > 1024, "Empty screenshot");
        eprintln!("{} · {} bytes", shot.text, image.len());
        let found = desktop.execute(
            &mut d,
            &DesktopAction::FindApplication {
                query: "notepad".into(),
            },
        )?;
        eprintln!("Notepad discovery length {}", found.text.len());
        let launched = desktop.execute(
            &mut d,
            &DesktopAction::Launch {
                app: "notepad".into(),
            },
        )?;
        ensure!(
            launched.target.to_lowercase().contains("notepad.exe")
                && launched.snapshot_id.is_some(),
            "No window snapshot"
        );
        let windows = desktop.execute(&mut d, &DesktopAction::ListWindows)?;
        ensure!(
            windows.text.to_lowercase().contains("notepad.exe"),
            "Not found in list_windows"
        );
        eprintln!("Notepad verified via launch, UIA and window list. No input sent.");
        Ok(())
    }

    #[test]
    fn fail_closed() {
        let click = DesktopAction::PressKey {
            window_id: 1,
            snapshot_id: "new".into(),
            key: "enter".into(),
            foreground: false,
        };
        assert!(authorize(Access::Off, &DesktopAction::ListWindows, true).is_err());
        assert!(authorize(Access::ReadOnly, &click, true).is_err());
        assert!(authorize(Access::Standard, &click, false).is_err());
        assert!(authorize(Access::Standard, &click, true).is_ok());
        let advanced = DesktopAction::MoveCursor { x: 0, y: 0 };
        assert!(authorize(Access::Standard, &advanced, true).is_err());
        assert!(authorize(Access::Advanced, &advanced, false).is_err());
        assert!(authorize(Access::Advanced, &advanced, true).is_ok());
    }
}
