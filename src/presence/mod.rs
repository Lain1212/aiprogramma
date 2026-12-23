//! Место программы в системе: одна копия, клавиши из любой программы, автозапуск и значок у часов.
pub mod grab;
#[cfg(windows)]
mod tray;

use anyhow::Result;
use std::{
    fs::{self, File, TryLockError},
    path::Path,
    sync::OnceLock,
};

pub const TITLE: &str = "LocalPC Agent";
/// Заголовок окошка строки: по нему его находит система.
pub const LINE: &str = "LocalPC Agent: строка";
pub const QUIET: &str = "--quiet";

/// Что выбрали в меню значка у часов.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Open,
    New,
    Stop,
    Power,
    Exit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Keys {
    modifiers: u32,
    key: u16,
}

impl Keys {
    pub const SUMMON: Self = Self { modifiers: 3, key: 0x20 };
    pub const F9: Self = Self { modifiers: 0, key: 0x78 };
    pub const PAUSE: Self = Self { modifiers: 0, key: 0x13 };
    pub const CTRL_ALT_J: Self = Self { modifiers: 3, key: 0x4A };
}

static LOCK: OnceLock<File> = OnceLock::new();

pub fn alone(data: &Path) -> bool {
    let open = |()| {
        File::options().create(true).write(true).truncate(false).open(data.join("app.lock"))
    };
    let file = fs::create_dir_all(data).and_then(open);
    let Ok(file) = file else { return true };
    if matches!(file.try_lock(), Err(TryLockError::WouldBlock)) {
        return false;
    }
    let _ = LOCK.set(file);
    true
}

pub fn quiet() -> bool {
    std::env::args().any(|a| a == QUIET)
}

#[cfg(windows)]
mod imp {
    use super::*;
    use anyhow::Context;
    use std::{
        ptr::null_mut,
        sync::{
            atomic::{AtomicU32, Ordering},
            mpsc,
        },
        thread,
    };
    use windows_sys::Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, HWND},
        Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute},
        System::{Registry::*, Threading::GetCurrentThreadId},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    };

    pub use super::tray::{Tray, call};

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

    pub(super) fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    fn find(title: &str) -> HWND {
        let (class, title) = (wide("Window Class"), wide(title));
        // SAFETY: строки завершены нулём и живут до конца вызова.
        unsafe { FindWindowW(class.as_ptr(), title.as_ptr()) }
    }

    /// Выводит окно программы вперёд.
    pub fn raise() {
        let window = find(TITLE);
        // SAFETY: несуществующее окно эти функции просто не находят.
        unsafe {
            if IsIconic(window) != 0 {
                ShowWindow(window, SW_RESTORE);
            }
            SetForegroundWindow(window);
        }
    }

    /// Скругляет углы окна без рамки. Windows 10 так не умеет, и там они останутся прямыми.
    pub fn round(title: &str) {
        let (what, how) = (DWMWA_WINDOW_CORNER_PREFERENCE as u32, DWMWCP_ROUND);
        let bytes = size_of_val(&how) as u32;
        // SAFETY: размер значения передан вместе с ним, несуществующее окно ничего не меняет.
        unsafe { DwmSetWindowAttribute(find(title), what, (&raw const how).cast(), bytes) };
    }

    /// Главный поток ждёт, не переставая отвечать системе. После первого окна на нём остаётся
    /// скрытое окно winit: если оно замолчит, начнут подвисать чужие программы.
    #[derive(Default)]
    pub struct Waiter(AtomicU32);

    impl Waiter {
        pub fn here(&self) {
            let mut message = MSG::default();
            // SAFETY: первый же вопрос об очереди создаёт её у этого потока.
            unsafe {
                PeekMessageW(&mut message, null_mut(), 0, 0, PM_NOREMOVE);
                self.0.store(GetCurrentThreadId(), Ordering::Release);
            }
        }

        pub fn wait(&self) {
            let mut message = MSG::default();
            // SAFETY: сообщение принадлежит этому потоку.
            unsafe {
                if GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        }

        pub fn wake(&self) {
            // SAFETY: поток, который ещё не ждёт, функция просто не находит.
            unsafe { PostThreadMessageW(self.0.load(Ordering::Acquire), WM_NULL, 0, 0) };
        }
    }

    pub struct Hotkey(u32);

    impl Hotkey {
        pub fn register(keys: Keys, action: impl Fn() + Send + 'static) -> Option<Self> {
            let (tx, rx) = mpsc::channel();
            // SAFETY: сочетание и очередь сообщений принадлежат этому потоку.
            thread::spawn(move || unsafe {
                let modifiers = keys.modifiers | MOD_NOREPEAT;
                let registered = RegisterHotKey(null_mut(), 1, modifiers, keys.key.into()) != 0;
                let _ = tx.send(registered.then(|| GetCurrentThreadId()));
                if !registered {
                    return;
                }
                let mut message = MSG::default();
                while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                    if message.message == WM_HOTKEY {
                        action();
                    }
                }
                UnregisterHotKey(null_mut(), 1);
            });
            rx.recv().ok().flatten().map(Self)
        }
    }

    impl Drop for Hotkey {
        fn drop(&mut self) {
            // SAFETY: поток ждёт сообщений и по этому заканчивает работу.
            unsafe { PostThreadMessageW(self.0, WM_QUIT, 0, 0) };
        }
    }

    pub fn autostart() -> bool {
        line().is_ok_and(|line| read(TITLE).as_deref() == Some(&line))
    }

    pub fn set_autostart(on: bool) -> Result<()> {
        write(TITLE, on.then(line).transpose()?.as_deref())
    }

    fn line() -> Result<String> {
        Ok(format!("\"{}\" {QUIET}", std::env::current_exe()?.display()))
    }

    pub(super) fn read(name: &str) -> Option<String> {
        let (key, name) = (wide(RUN), wide(name));
        let mut text = vec![0u16; 1024];
        let mut bytes = (text.len() * 2) as u32;
        // SAFETY: размер буфера передан в байтах, строка в ответе завершена нулём.
        let code = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                text.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        let end = text.iter().position(|c| *c == 0)?;
        (code == 0).then(|| String::from_utf16_lossy(&text[..end]))
    }

    pub(super) fn write(name: &str, value: Option<&str>) -> Result<()> {
        let (key, name) = (wide(RUN), wide(name));
        // SAFETY: все строки завершены нулём, размер данных передан в байтах.
        let code = unsafe {
            match value.map(wide) {
                Some(text) => RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    key.as_ptr(),
                    name.as_ptr(),
                    REG_SZ,
                    text.as_ptr().cast(),
                    (text.len() * 2) as u32,
                ),
                None => RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()),
            }
        };
        if code == 0 || value.is_none() && code == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        Err(std::io::Error::from_raw_os_error(code as i32))
            .context("Windows не дала изменить автозапуск")
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    use std::sync::{Condvar, Mutex, PoisonError};

    #[derive(Default)]
    pub struct Waiter(Mutex<bool>, Condvar);

    impl Waiter {
        pub fn here(&self) {}

        pub fn wait(&self) {
            let rung = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            let wait = self.1.wait_while(rung, |rung| !*rung);
            *wait.unwrap_or_else(PoisonError::into_inner) = false;
        }

        pub fn wake(&self) {
            *self.0.lock().unwrap_or_else(PoisonError::into_inner) = true;
            self.1.notify_all();
        }
    }

    pub struct Tray;

    impl Tray {
        pub fn new(
            _: &Path,
            _: impl Fn() -> Vec<(Choice, &'static str)> + Send + 'static,
            _: impl Fn(Choice) + Send + 'static,
        ) -> Option<Self> {
            None
        }
        pub fn show(&self, _: bool) {}
        pub fn shown(&self) -> bool {
            false
        }
        pub fn tell(&self, _: &str, _: &str) {}
    }

    pub struct Hotkey;

    impl Hotkey {
        pub fn register(_: Keys, _: impl Fn() + Send + 'static) -> Option<Self> {
            None
        }
    }
    pub fn call(_: &Path) {}
    pub fn raise() {}
    pub fn round(_: &str) {}
    pub fn autostart() -> bool {
        false
    }
    pub fn set_autostart(_: bool) -> Result<()> {
        anyhow::bail!("Автозапуск работает только в Windows")
    }
}

pub use imp::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_second_copy_knows_about_the_first() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        let other = File::create(dir.join("app.lock")).unwrap();
        other.lock().unwrap();
        assert!(!alone(&dir));
        drop(other);
        assert!(alone(&dir));
    }

    #[cfg(windows)]
    #[test]
    fn autostart_can_be_turned_on_and_off() {
        let name = format!("LocalPC test {}", uuid::Uuid::new_v4());
        write(&name, Some("\"C:\\Папка\\a.exe\" --quiet")).unwrap();
        assert_eq!(read(&name).as_deref(), Some("\"C:\\Папка\\a.exe\" --quiet"));
        write(&name, None).unwrap();
        write(&name, None).unwrap();
        assert_eq!(read(&name), None);
    }
}
