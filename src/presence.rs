//! Место приложения в Windows: одна копия за раз, вызов горячей клавишей из любой
//! программы и запуск вместе с системой.
use anyhow::Result;
use std::{
    fs::{self, File, TryLockError},
    path::Path,
    sync::OnceLock,
};

pub const TITLE: &str = "LocalPC Agent";
/// С этим словом приложение запускается свёрнутым и без модели.
pub const QUIET: &str = "--quiet";

static LOCK: OnceLock<File> = OnceLock::new();

/// Вторая копия держала бы в памяти вторую модель. false — приложение уже открыто.
/// Windows снимает замок сама, даже если приложение упало.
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
    use std::{ptr::null_mut, sync::mpsc, thread};
    use windows_sys::Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, HWND},
        System::{Registry::*, Threading::GetCurrentThreadId},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    };

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    fn window() -> HWND {
        let (class, title) = (wide("Window Class"), wide(TITLE));
        // SAFETY: строки завершены нулём и живут до конца вызова.
        unsafe { FindWindowW(class.as_ptr(), title.as_ptr()) }
    }

    fn raise(window: HWND) {
        // SAFETY: несуществующее окно эти функции просто не находят.
        unsafe {
            if IsIconic(window) != 0 {
                ShowWindow(window, SW_RESTORE);
            }
            SetForegroundWindow(window);
        }
    }

    pub fn show() {
        let window = window();
        if !window.is_null() {
            raise(window);
        }
    }

    /// Показывает окно, а если оно уже впереди, убирает его.
    fn toggle() {
        let window = window();
        if window.is_null() {
            return;
        }
        // SAFETY: см. raise.
        unsafe {
            if GetForegroundWindow() == window {
                ShowWindow(window, SW_MINIMIZE);
            } else {
                raise(window);
            }
        }
    }

    /// Ctrl+Alt+Пробел, пока жив этот объект. Нажатия других клавиш не видны.
    pub struct Hotkey(u32);

    impl Hotkey {
        /// None, если сочетание занято другой программой.
        pub fn register() -> Option<Self> {
            let (tx, rx) = mpsc::channel();
            // SAFETY: сочетание и очередь сообщений принадлежат этому потоку.
            thread::spawn(move || unsafe {
                let keys = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
                let registered = RegisterHotKey(null_mut(), 1, keys, VK_SPACE.into()) != 0;
                let _ = tx.send(registered.then(|| GetCurrentThreadId()));
                if !registered {
                    return;
                }
                let mut message = MSG::default();
                while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                    if message.message == WM_HOTKEY {
                        toggle();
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

    /// Запускается ли приложение вместе с Windows, и именно из этой папки.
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

    pub struct Hotkey;

    impl Hotkey {
        pub fn register() -> Option<Self> {
            None
        }
    }
    pub fn show() {}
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
