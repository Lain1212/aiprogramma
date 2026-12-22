//! Управление окнами Windows. Одна операция за раз, в отдельном потоке.
//! Модель не передаёт сюда ни имён инструментов драйвера, ни путей, ни команд.
mod auto;
mod desktop;
#[cfg(windows)]
mod driver;
#[cfg(windows)]
mod runtime;
#[cfg(not(windows))]
mod unsupported;
#[cfg(not(windows))]
use unsupported::{driver, runtime};

use anyhow::{Result, ensure};
use desktop::Desktop;
pub use desktop::{Button, DesktopAction, Direction, Observation};
use driver::Driver;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::Duration,
};

/// Драйвер отказался ещё до ввода. Повторить другим способом безопасно.
#[derive(Debug)]
struct NotSent(String);

impl std::fmt::Display for NotSent {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NotSent {}

/// Решение принимает только приложение, из ответа модели его не получить.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Approval {
    /// Действие, которое ничего не меняет.
    Ordinary,
    /// Пользователь разрешил.
    Once,
    /// Проверить, действует ли разрешение на окно.
    Check,
    /// Пользователь разрешил простой ввод в этом окне.
    GrantWindow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Consent {
    Once,
    OfferWindow,
}

#[derive(Debug, Clone)]
pub struct Request {
    pub action: DesktopAction,
    pub approval: Approval,
    pub task: String,
}

pub enum Event {
    Done(Observation),
    /// Ничего не сделано, нужно согласие.
    NeedsConsent(Consent),
    Failed(String),
}

#[derive(Default)]
struct Worker {
    driver: Option<Driver>,
    desktop: Desktop,
    task: String,
    offered: Option<DesktopAction>,
}

impl Worker {
    fn disconnect(&mut self) {
        *self = Self::default();
    }
    fn connected(&mut self) -> bool {
        self.driver.as_mut().is_some_and(Driver::alive)
    }
    fn run(&mut self, req: &Request, stop: &Arc<AtomicBool>) -> Result<Event> {
        let offered = self.offered.take();
        authorize(&req.action, req.approval)?;
        ensure!(!req.task.is_empty(), "Отсутствует активная задача");
        if req.approval == Approval::GrantWindow {
            ensure!(
                req.task == self.task && offered.as_ref() == Some(&req.action) && self.connected(),
                "Запрос согласия устарел. Требуется повторное наблюдение"
            );
        }
        if !self.connected() {
            self.disconnect();
            let exe = runtime::ensure()?;
            ensure!(!stop.load(Ordering::Acquire), "Остановлено");
            self.driver = Some(Driver::connect(&exe, stop.clone())?);
        }
        if self.task != req.task {
            self.desktop = Desktop::default();
            self.task = req.task.clone();
        }
        let mut action = req.action.clone();
        if let Some(driver) = &mut self.driver {
            self.desktop.glance(driver, &mut action)?;
        }
        if let Some(consent) = self.desktop.prepare(&action, req.approval)? {
            if consent == Consent::OfferWindow {
                self.offered = Some(req.action.clone());
            }
            return Ok(Event::NeedsConsent(consent));
        }
        ensure!(!stop.load(Ordering::Acquire), "Остановлено");
        let driver = self
            .driver
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("Потеряно подключение"))?;
        self.desktop.execute(driver, &action).map(Event::Done)
    }
}

fn authorize(action: &DesktopAction, approval: Approval) -> Result<()> {
    let restricted = action.needs_confirmation() || action.advanced();
    match approval {
        Approval::Once => Ok(()),
        Approval::Ordinary => {
            ensure!(!restricted, "Не подтверждено пользователем");
            Ok(())
        }
        Approval::Check | Approval::GrantWindow => {
            ensure!(restricted, "Согласие не требуется");
            Ok(())
        }
    }
}

fn serve(
    rx: Receiver<Request>,
    tx: Sender<Event>,
    stop: Arc<AtomicBool>,
    wake: Arc<dyn Fn() + Send + Sync>,
) {
    let mut worker = Worker::default();
    while !stop.load(Ordering::Acquire) {
        let req = match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(req) => req,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
        };
        let event = worker.run(&req, &stop).unwrap_or_else(|e| {
            worker.desktop = Desktop::default();
            Event::Failed(format!("{e:#}"))
        });
        if stop.load(Ordering::Acquire) || tx.send(event).is_err() {
            break;
        }
        wake();
    }
    // Интерфейс узнаёт об остановке горячей клавишей.
    wake();
}

// Global shortcut while enabled, including when another application has focus.
// A dedicated message queue can trip the driver's cancellation flag even when
// the UI thread is busy. No keystroke logging or injection.
#[cfg(windows)]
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

#[cfg(not(windows))]
fn hotkey(_: Arc<AtomicBool>, _: Arc<AtomicBool>) {}

struct Link {
    tx: Sender<Request>,
    rx: Receiver<Event>,
    stop: Arc<AtomicBool>,
    registered: Arc<AtomicBool>,
}

/// Подключение живёт, пока идёт работа с окнами. Ctrl+Alt+F8 обрывает её
/// из любой программы.
#[derive(Default)]
pub struct Computer {
    link: Option<Link>,
}

impl Computer {
    pub fn submit(&mut self, req: Request, wake: Arc<dyn Fn() + Send + Sync>) -> Result<()> {
        if self.link.as_ref().is_some_and(|l| l.stop.load(Ordering::Acquire)) {
            self.link = None;
        }
        if self.link.is_none() {
            let (tx, requests) = mpsc::channel();
            let (events, rx) = mpsc::channel();
            let stop = Arc::<AtomicBool>::default();
            let registered = Arc::<AtomicBool>::default();
            let flag = stop.clone();
            thread::Builder::new()
                .name("computer-use".into())
                .spawn(move || serve(requests, events, flag, wake))?;
            let (flag, reg) = (stop.clone(), registered.clone());
            thread::Builder::new().name("cua-stop".into()).spawn(move || hotkey(flag, reg))?;
            self.link = Some(Link { tx, rx, stop, registered });
        }
        if let Some(link) = &self.link {
            link.tx.send(req).map_err(|_| anyhow::anyhow!("Управление окнами остановлено"))?;
        }
        Ok(())
    }

    pub fn poll(&mut self) -> Option<Event> {
        self.link.as_ref()?.rx.try_recv().ok()
    }

    /// Вместо окон — каналы, по которым отвечает тест.
    #[cfg(test)]
    pub fn fake() -> (Self, Receiver<Request>, Sender<Event>) {
        let (tx, requests) = mpsc::channel();
        let (events, rx) = mpsc::channel();
        let link = Link { tx, rx, stop: Arc::default(), registered: Arc::default() };
        (Self { link: Some(link) }, requests, events)
    }

    /// Нажата горячая клавиша остановки.
    pub fn interrupted(&self) -> bool {
        self.link.as_ref().is_some_and(|l| l.stop.load(Ordering::Acquire))
    }

    pub fn shortcut(&self) -> bool {
        self.link.as_ref().is_some_and(|l| l.registered.load(Ordering::Acquire))
    }

    pub fn stop(&mut self) {
        if let Some(link) = self.link.take() {
            link.stop.store(true, Ordering::Release);
        }
    }
}

impl Drop for Computer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enter() -> DesktopAction {
        DesktopAction::PressKey {
            window_id: 5,
            snapshot_id: "current".into(),
            key: "ctrl+b".into(),
            foreground: true,
        }
    }

    #[test]
    fn no_window_consent_without_a_matching_offer_on_the_same_task() {
        let request =
            Request { action: enter(), approval: Approval::GrantWindow, task: "new".into() };
        let mut worker =
            Worker { task: "old".into(), offered: Some(enter()), ..Default::default() };
        assert!(worker.run(&request, &Arc::default()).is_err());
        assert!(worker.offered.is_none());
        worker.task = "new".into();
        assert!(worker.run(&request, &Arc::default()).is_err());
        assert!(worker.driver.is_none());
    }

    #[test]
    fn input_never_runs_without_consent() {
        assert!(authorize(&DesktopAction::ListWindows, Approval::Ordinary).is_ok());
        assert!(authorize(&DesktopAction::ListWindows, Approval::GrantWindow).is_err());
        assert!(authorize(&enter(), Approval::Ordinary).is_err());
        assert!(authorize(&enter(), Approval::Once).is_ok());
        let cursor = DesktopAction::MoveCursor { x: 0, y: 0 };
        assert!(authorize(&cursor, Approval::Ordinary).is_err());
    }

    #[test]
    #[cfg(windows)]
    #[ignore = "interactive Windows only, opens Notepad without editing"]
    fn windows_notepad_and_desktop() -> Result<()> {
        let exe = std::path::PathBuf::from(std::env::var("TEST_CUA_DRIVER")?);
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

    /// Весь путь без модели: открыть, напечатать, сохранить под новым именем.
    #[test]
    #[cfg(windows)]
    #[ignore = "interactive Windows only, types into a new Notepad window and saves a file"]
    fn native_notepad_saves_a_file() -> Result<()> {
        use anyhow::{Context, bail};
        let dir = std::env::temp_dir().join(format!("СИСЮЛИ {}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir)?;
        let file = dir.join("СИСЮЛИ.txt");
        let exe = std::path::PathBuf::from(std::env::var("TEST_CUA_DRIVER")?);
        let mut worker = Worker {
            driver: Some(Driver::connect(&exe, Arc::default())?),
            task: "t".into(),
            ..Default::default()
        };
        let mut total = 0.;
        let mut step = |action: serde_json::Value| -> Result<Observation> {
            let action: DesktopAction = serde_json::from_value(action)?;
            let request = Request { action, approval: Approval::Once, task: "t".into() };
            let start = std::time::Instant::now();
            let result = worker.run(&request, &Arc::default());
            let time = start.elapsed().as_secs_f32();
            total += time;
            println!("{time:.1} с · {}", request.action.summary());
            let Event::Done(seen) = result? else { bail!("неожиданный вопрос") };
            println!("{}\nкартинка: {}\n", seen.text, seen.image.is_some());
            Ok(seen)
        };
        use serde_json::json;
        let opened = step(json!({"op":"launch","app":"notepad"}))?;
        let id = opened.window.context("окно не найдено")?;
        let typed = step(json!({"op":"type_text","window_id":id,"text":"СИСЮЛИ"}))?;
        ensure!(typed.verified, "текст не подтверждён");
        let dialog = step(json!({"op":"press_key","window_id":id,"key":"ctrl+s"}))?;
        ensure!(dialog.moved && dialog.window != Some(id), "окно сохранения не открылось");
        let saved = step(json!({"op":"type_text","window_id":dialog.window,"text":file,"enter":true}))?;
        ensure!(saved.moved && saved.window == Some(id), "окно сохранения не закрылось");
        let text = std::fs::read_to_string(&file)?;
        ensure!(text.trim_start_matches('\u{feff}') == "СИСЮЛИ", "в файле {text:?}");
        // То же окно сохранения, но через меню.
        let mut choose = |seen: &Observation, item: &str| -> Result<Observation> {
            let named = |label: &str| label.to_lowercase().starts_with(item);
            let found = seen.element_labels.iter().find(|(_, label)| named(label));
            let (index, _) = found.with_context(|| format!("не видно {item}"))?;
            step(json!({"op":"click","window_id":seen.window,"snapshot_id":seen.snapshot_id,
                "element_index":index}))
        };
        let menu = choose(&saved, "menuitem \"file")?;
        let again = choose(&menu, "menuitem \"save as")?;
        ensure!(again.files, "окно сохранения не открылось из меню");
        // Окно выбора файла ещё догружается: модель в таком случае смотрит на него снова.
        step(json!({"op":"inspect","window_id":again.window}))?;
        let back = step(json!({"op":"press_key","window_id":again.window,"key":"escape"}))?;
        ensure!(back.window == Some(id), "окно сохранения не закрылось");
        let closed = step(json!({"op":"press_key","window_id":id,"key":"alt+f4"}))?;
        ensure!(closed.moved, "Блокнот не закрылся");
        println!("ИТОГ: восемь действий за {total:.1} с");
        Ok(())
    }
}
