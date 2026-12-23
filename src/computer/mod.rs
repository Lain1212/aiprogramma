mod arrange;
mod auto;
mod desktop;
#[cfg(windows)]
mod driver;
#[cfg(windows)]
mod runtime;
mod screen;
#[cfg(not(windows))]
mod unsupported;
#[cfg(not(windows))]
use unsupported::{driver, runtime};

use anyhow::{Result, ensure};
use desktop::Desktop;
pub use arrange::{Arrange, appeared, arrange, known};
#[cfg(test)]
pub use arrange::opened;
pub use screen::screen;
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

#[derive(Debug)]
struct NotSent(String);

impl std::fmt::Display for NotSent {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NotSent {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Approval {
    Ordinary,
    Trusted,
    Once,
    Check,
    GrantWindow,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Consent {
    Once,
    OfferWindow,
    Harm(String, &'static str),
}

#[derive(Debug, Clone)]
pub struct Request {
    pub action: DesktopAction,
    pub approval: Approval,
    pub task: String,
    pub harm: fn(&str) -> Option<&'static str>,
}

pub enum Event {
    Done(Observation),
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
        if req.approval != Approval::Once
            && let Some(label) = self.desktop.label(&action)
            && let Some(why) = (req.harm)(label)
        {
            return Ok(Event::NeedsConsent(Consent::Harm(label.to_owned(), why)));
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
    let restricted = action.restricted();
    match approval {
        Approval::Once | Approval::Trusted => Ok(()),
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
    wake();
}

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

    #[cfg(test)]
    pub fn fake() -> (Self, Receiver<Request>, Sender<Event>) {
        let (tx, requests) = mpsc::channel();
        let (events, rx) = mpsc::channel();
        let link = Link { tx, rx, stop: Arc::default(), registered: Arc::default() };
        (Self { link: Some(link) }, requests, events)
    }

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
            Request { action: enter(), approval: Approval::GrantWindow, task: "new".into(), harm: |_| None };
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

    #[cfg(windows)]
    fn live() -> Result<Worker> {
        let exe = std::path::PathBuf::from(std::env::var("TEST_CUA_DRIVER")?);
        Ok(Worker { driver: Some(Driver::connect(&exe, Arc::default())?), task: "t".into(), ..Default::default() })
    }

    #[cfg(windows)]
    fn act(worker: &mut Worker, action: serde_json::Value) -> Result<Observation> {
        let action: DesktopAction = serde_json::from_value(action)?;
        let request = Request { action, approval: Approval::Once, task: "t".into(), harm: |_| None };
        let start = std::time::Instant::now();
        let result = worker.run(&request, &Arc::default());
        println!("{:.1} с · {}", start.elapsed().as_secs_f32(), request.action.summary());
        let Event::Done(seen) = result? else { anyhow::bail!("неожиданный вопрос") };
        println!("{}\nкартинка: {}\n", seen.text, seen.image.is_some());
        Ok(seen)
    }

    #[test]
    #[cfg(windows)]
    #[ignore = "interactive Windows only, opens Notepad with a missing file"]
    fn native_question_is_answered() -> Result<()> {
        use anyhow::Context;
        use serde_json::json;
        let dir = std::env::temp_dir().join(format!("Вопрос {}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir)?;
        let file = dir.join("новый.txt");
        let mut worker = live()?;
        let mut notepad = std::process::Command::new("notepad").arg(&file).spawn()?;
        crate::pointer::begin(true);
        let mut question = None;
        for _ in 0..100 {
            std::thread::sleep(std::time::Duration::from_millis(200));
            let driver = worker.driver.as_mut().context("нет драйвера")?;
            let list = driver.call("list_windows", json!({"on_screen_only":true}))?;
            let list = list["structuredContent"]["windows"].as_array().cloned().unwrap_or_default();
            question = list.iter().find(|w| w["title"] == "Notepad").cloned();
            if question.is_some() {
                break;
            }
        }
        let question = question.context("Блокнот не спросил про новый файл")?;
        let seen = act(&mut worker, json!({"op":"inspect","window_id":question["window_id"]}))?;
        let yes = seen.element_labels.iter().find(|(_, label)| label.to_lowercase().starts_with("button \"yes"));
        let (index, _) = yes.context("не видно кнопки")?;
        let done = act(&mut worker, json!({"op":"click","window_id":seen.window,"snapshot_id":seen.snapshot_id,
            "element_index":index}))?;
        crate::pointer::begin(false);
        let _ = notepad.kill();
        ensure!(done.moved && file.is_file(), "кнопка не нажалась");
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    #[ignore = "interactive Windows only, types into a new Notepad window and saves a file"]
    fn native_notepad_saves_a_file() -> Result<()> {
        use anyhow::Context;
        let dir = std::env::temp_dir().join(format!("СИСЮЛИ {}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir)?;
        let file = dir.join("СИСЮЛИ.txt");
        let worker = std::cell::RefCell::new(live()?);
        let mut total = 0.;
        let mut step = |action: serde_json::Value| -> Result<Observation> {
            let start = std::time::Instant::now();
            let seen = act(&mut worker.borrow_mut(), action);
            total += start.elapsed().as_secs_f32();
            seen
        };
        use serde_json::json;
        crate::pointer::begin(true);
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
        let mut choose = |seen: &Observation, item: &str| -> Result<Observation> {
            let named = |label: &str| label.to_lowercase().starts_with(item);
            let found = seen.element_labels.iter().find(|(_, label)| named(label));
            let (index, _) = found.with_context(|| format!("не видно {item}"))?;
            step(json!({"op":"click","window_id":seen.window,"snapshot_id":seen.snapshot_id,
                "element_index":index}))
        };
        {
            let mut worker = worker.borrow_mut();
            let driver = worker.driver.as_mut().context("нет драйвера")?;
            let list = driver.call("list_windows", json!({"on_screen_only":true}))?;
            let list = list["structuredContent"]["windows"].as_array().cloned().unwrap_or_default();
            let others = list.iter().filter(|w| {
                w["window_id"] != id && w["pid"] != std::process::id() && w["title"] != "" && w["minimized"] == false
            });
            let other = others.max_by_key(|w| w["z_index"].as_i64()).context("другого окна нет")?;
            println!("Вперёд выходит {}", other["title"]);
            driver.call("bring_to_front", json!({"pid":other["pid"],"window_id":other["window_id"]}))?;
            ensure!(!Driver::front(id), "Блокнот остался впереди");
        }
        let menu = choose(&saved, "menuitem \"file")?;
        crate::pointer::screen("notepad");
        let again = choose(&menu, "menuitem \"save as")?;
        ensure!(again.files, "окно сохранения не открылось из меню");
        let back = step(json!({"op":"press_key","window_id":again.window,"key":"escape"}))?;
        ensure!(back.window == Some(id), "окно сохранения не закрылось");
        let mut closed = step(json!({"op":"press_key","window_id":id,"key":"alt+f4"}))?;
        if !closed.moved {
            let close = |label: &str| label.eq_ignore_ascii_case("button \"close\"");
            let found = back.element_labels.iter().find(|(_, label)| close(label));
            let (index, _) = found.context("не видно кнопки закрытия")?;
            closed = step(json!({"op":"click","window_id":id,"snapshot_id":closed.snapshot_id,
                "element_index":index}))?;
        }
        ensure!(closed.moved, "Блокнот не закрылся");
        crate::pointer::begin(false);
        println!("ИТОГ: вся работа с Блокнотом за {total:.1} с");
        Ok(())
    }
}
