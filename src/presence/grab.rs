use anyhow::Result;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Grabbed {
    pub text: String,
    pub program: String,
    pub window: isize,
    pub area: [i32; 4],
}

#[cfg(not(windows))]
pub fn grab() -> Grabbed {
    Grabbed::default()
}

#[cfg(not(windows))]
pub fn paste(_: isize, _: &str) -> Result<()> {
    anyhow::bail!("Вставлять в другие программы можно только в Windows")
}

#[cfg(windows)]
pub use imp::{grab, paste};

#[cfg(windows)]
mod imp {
    use super::*;
    use anyhow::{Context, ensure};
    use std::{
        ptr::null_mut,
        thread::sleep,
        time::{Duration, Instant},
    };
    use windows_sys::Win32::{
        Foundation::{GlobalFree, HWND},
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
        System::{DataExchange::*, Memory::*},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    };

    const STEP: Duration = Duration::from_millis(10);
    const LONGEST: usize = 20_000;

    fn wait(longest: u64, ready: impl Fn() -> bool) -> bool {
        let start = Instant::now();
        while !ready() {
            if start.elapsed() > Duration::from_millis(longest) {
                return false;
            }
            sleep(STEP);
        }
        true
    }

    fn released() -> bool {
        let keys = [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN, VK_SPACE];
        wait(1500, || keys.iter().all(|key| unsafe { GetAsyncKeyState((*key).into()) } >= 0))
    }

    fn press(modifier: VIRTUAL_KEY, key: VIRTUAL_KEY) {
        let input = |key: VIRTUAL_KEY, up: bool| {
            let far = if key == VK_INSERT { KEYEVENTF_EXTENDEDKEY } else { 0 };
            let code = unsafe { MapVirtualKeyW(key.into(), MAPVK_VK_TO_VSC) } as u16;
            let flags = far | if up { KEYEVENTF_KEYUP } else { 0 };
            let ki = KEYBDINPUT { wVk: key, wScan: code, dwFlags: flags, time: 0, dwExtraInfo: 0 };
            INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }
        };
        let keys = [input(modifier, false), input(key, false), input(key, true), input(modifier, true)];
        unsafe { SendInput(keys.len() as u32, keys.as_ptr(), size_of::<INPUT>() as i32) };
    }

    fn opened<T>(work: impl FnOnce() -> T) -> Option<T> {
        unsafe {
            wait(300, || OpenClipboard(null_mut()) != 0).then(|| {
                let result = work();
                CloseClipboard();
                result
            })
        }
    }

    struct Kept(Vec<(u32, Vec<u8>)>);

    impl Kept {
        fn take() -> Self {
            let plain = |format: u32| !matches!(format, 2 | 3 | 9 | 14 | 0x80..=0x8E | 0x200..=0x3FF);
            let read = || {
                let (mut all, mut format) = (Vec::new(), 0);
                loop {
                    unsafe {
                        format = EnumClipboardFormats(format);
                        if format == 0 {
                            return all;
                        }
                        let data = if plain(format) { GetClipboardData(format) } else { null_mut() };
                        let bytes = if data.is_null() { null_mut() } else { GlobalLock(data) };
                        if !bytes.is_null() {
                            let size = GlobalSize(data);
                            all.push((format, std::slice::from_raw_parts(bytes.cast::<u8>(), size).to_vec()));
                            GlobalUnlock(data);
                        }
                    }
                }
            };
            Self(opened(read).unwrap_or_default())
        }

        fn give_back(self) {
            opened(|| {
                unsafe {
                    EmptyClipboard();
                    for (format, bytes) in &self.0 {
                        let data = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1));
                        let place = if data.is_null() { null_mut() } else { GlobalLock(data) };
                        if place.is_null() {
                            continue;
                        }
                        std::ptr::copy_nonoverlapping(bytes.as_ptr(), place.cast(), bytes.len());
                        GlobalUnlock(data);
                        if SetClipboardData(*format, data).is_null() {
                            GlobalFree(data);
                        }
                    }
                }
            });
        }
    }

    fn selected() -> Option<String> {
        let kept = Kept::take();
        let count = || unsafe { GetClipboardSequenceNumber() };
        let before = count();
        press(VK_CONTROL, VK_INSERT);
        if !wait(400, || count() != before) {
            return None;
        }
        sleep(STEP * 3);
        let text = arboard::Clipboard::new().and_then(|mut clipboard| clipboard.get_text());
        kept.give_back();
        text.ok()
    }

    fn area(window: HWND) -> [i32; 4] {
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe { GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut info) };
        let work = info.rcWork;
        [work.left, work.top, work.right - work.left, work.bottom - work.top]
    }

    fn named(window: HWND) -> String {
        let mut text = [0u16; 200];
        let length = unsafe { GetWindowTextW(window, text.as_mut_ptr(), text.len() as i32) };
        String::from_utf16_lossy(&text[..length.max(0) as usize])
    }

    pub fn grab() -> Grabbed {
        let mut owner = 0;
        let window = unsafe {
            let window = GetForegroundWindow();
            GetWindowThreadProcessId(window, &mut owner);
            window
        };
        let ours = window.is_null() || owner == std::process::id();
        let text = if ours || !released() { None } else { selected() };
        Grabbed {
            text: crate::text::clip(text.unwrap_or_default().trim(), LONGEST),
            program: if ours { String::new() } else { named(window) },
            window: if ours { 0 } else { window as isize },
            area: area(window),
        }
    }

    pub fn paste(window: isize, text: &str) -> Result<()> {
        let target = window as HWND;
        let front = || unsafe { GetForegroundWindow() } == target;
        unsafe { SetForegroundWindow(target) };
        let ready = wait(1000, front) && released();
        let kept = if ready { Kept::take() } else { Kept(Vec::new()) };
        let lines = text.replace("\r\n", "\n").replace('\n', "\r\n");
        arboard::Clipboard::new()
            .and_then(|mut clipboard| clipboard.set_text(lines))
            .context("Буфер обмена занят другой программой")?;
        ensure!(ready, "Программа не вышла вперёд. Ответ скопирован, вставьте его сами: Ctrl+V");
        press(VK_SHIFT, VK_INSERT);
        sleep(Duration::from_millis(500));
        kept.give_back();
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        #[ignore = "Нужен рабочий стол"]
        fn native_selection_is_taken_and_replaced() {
            let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
            std::fs::create_dir(&dir).unwrap();
            let file = dir.join("выделенное.txt");
            std::fs::write(&file, "\u{feff}Привет, мир\r\nвторая строка").unwrap();
            let mut program = std::process::Command::new("notepad.exe").arg(&file).spawn().unwrap();
            let title: Vec<u16> = "выделенное".encode_utf16().collect();
            let ahead = || {
                let name = named(unsafe { GetForegroundWindow() });
                name.encode_utf16().collect::<Vec<_>>().starts_with(&title)
            };
            assert!(wait(20_000, ahead), "блокнот не открылся");
            let before = "то, что лежало раньше";
            arboard::Clipboard::new().unwrap().set_text(before).unwrap();
            let kept = || arboard::Clipboard::new().unwrap().get_text().unwrap();
            let nothing = grab();
            assert_eq!((nothing.text.as_str(), kept().as_str()), ("", before));
            assert!(nothing.area[2] > 0 && nothing.program.contains("выделенное"));

            press(VK_CONTROL, VK_A);
            let start = Instant::now();
            let grabbed = grab();
            println!("ИТОГ выделенное взято за {} мс", start.elapsed().as_millis());
            assert_eq!(grabbed.text, "Привет, мир\r\nвторая строка");
            assert_eq!(kept(), before, "буфер обмена не вернулся");

            paste(grabbed.window, "Hello, world\nsecond line").unwrap();
            press(VK_CONTROL, VK_A);
            assert_eq!(grab().text, "Hello, world\r\nsecond line");
            assert_eq!(kept(), before, "буфер обмена не вернулся после вставки");
            program.kill().and_then(|()| program.wait()).unwrap();
        }
    }
}
