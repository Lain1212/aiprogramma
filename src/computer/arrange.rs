use crate::text::clip;
use anyhow::{Result, bail, ensure};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

/// Как называют программу и её файл. Первым идёт имя, под которым её открывает драйвер.
const APPS: [&[&str]; 13] = [
    &["notepad", "блокнот"],
    &["explorer", "проводник"],
    &["excel", "microsoft excel"],
    &["word", "microsoft word", "winword"],
    &["calc", "калькулятор", "calculator", "calculatorapp"],
    &["paint", "mspaint"],
    &["settings", "параметры", "настройки", "systemsettings"],
    &["edge", "microsoft edge", "msedge"],
    &["chrome", "google chrome", "хром"],
    &["firefox", "mozilla firefox"],
    &["zen", "zen browser"],
    &["libreoffice_calc", "libreoffice calc"],
    &["libreoffice_writer", "libreoffice writer"],
];

pub fn known(name: &str) -> Option<&'static [&'static str]> {
    let name = plain(name);
    APPS.into_iter().find(|names| names.contains(&name.trim_end_matches(".exe")))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrange {
    Minimize,
    Maximize,
    Close,
}

#[derive(Debug)]
struct Frame {
    id: isize,
    title: String,
    program: String,
    minimized: bool,
}

/// Edge прячет в заголовок невидимые знаки.
fn plain(text: &str) -> String {
    let text = text.replace('\u{200b}', "").replace('\u{a0}', " ");
    text.trim().to_lowercase().replace('ё', "е")
}

fn mentions(title: &str, name: &str) -> bool {
    let inside = |at: usize| title[..at].chars().next_back().is_some_and(char::is_alphanumeric);
    title.match_indices(name).any(|(at, _)| !inside(at))
}

/// По программе подходят все её окна, по заголовку одно, верхнее.
fn pick<'a>(frames: &'a [Frame], name: &str) -> Vec<&'a Frame> {
    let name = plain(name);
    let one = [name.trim_end_matches(".exe")];
    let names = known(&name).unwrap_or(&one);
    let found: Vec<_> = frames.iter().filter(|f| names.contains(&f.program.as_str())).collect();
    if !found.is_empty() {
        return found;
    }
    let exact = |f: &&Frame| names.contains(&plain(&f.title).as_str());
    let close = |f: &&Frame| names.iter().any(|name| mentions(&plain(&f.title), name));
    frames.iter().find(exact).or_else(|| frames.iter().find(close)).into_iter().collect()
}

/// Открытые окна: программа, заголовок, свёрнуто ли.
#[cfg(test)]
pub fn opened() -> Vec<(String, String, bool)> {
    imp::frames().into_iter().map(|f| (f.program, plain(&f.title), f.minimized)).collect()
}

fn choose<'a>(frames: &'a [Frame], name: &str, order: Arrange) -> Result<Vec<&'a Frame>> {
    let chosen: Vec<_> = match plain(name).as_str() {
        "all" | "все" => {
            ensure!(order != Arrange::Close, "Все окна сразу не закрываются. Назови программу");
            frames.iter().filter(|f| order == Arrange::Maximize || !f.minimized).collect()
        }
        "" | "current" | "текущее" => frames.iter().find(|f| !f.minimized).into_iter().collect(),
        _ => pick(frames, name),
    };
    if chosen.is_empty() {
        let open: Vec<_> = frames.iter().take(20).collect();
        match open.is_empty() {
            true => bail!("Открытых окон нет"),
            false => bail!("Окна «{}» нет. Открыты: {}", clip(name, 60), list(&open)),
        }
    }
    Ok(chosen)
}

fn list(frames: &[&Frame]) -> String {
    let titles: Vec<_> = frames.iter().map(|f| format!("«{}»", clip(&f.title, 60))).collect();
    titles.join(", ")
}

/// Ждёт окно, в заголовке которого есть это имя.
pub fn appeared(name: &str, stop: &AtomicBool) -> Result<Option<String>> {
    let name = plain(name);
    for _ in 0..50 {
        let found = imp::frames().into_iter().find(|f| !f.minimized && mentions(&plain(&f.title), &name));
        if let Some(frame) = found {
            return Ok(Some(clip(&frame.title, 80)));
        }
        ensure!(!stop.load(Ordering::Acquire), "Остановлено");
        thread::sleep(Duration::from_millis(200));
    }
    Ok(None)
}

/// Второе значение — точно ли всё получилось.
pub fn arrange(name: &str, order: Arrange, stop: &AtomicBool) -> Result<(String, bool)> {
    ensure!(cfg!(windows), "Управление окнами работает только в Windows");
    let frames = imp::frames();
    let chosen = choose(&frames, name, order)?;
    for frame in &chosen {
        imp::send(frame.id, order);
    }
    let mut left = chosen.clone();
    for _ in 0..100 {
        left.retain(|frame| !imp::reached(frame.id, order));
        if left.is_empty() {
            let done = match order {
                Arrange::Minimize => "Свёрнуто",
                Arrange::Maximize => "Развёрнуто на весь экран",
                Arrange::Close => "Закрыто",
            };
            return Ok((format!("{done}: {}", list(&chosen)), true));
        }
        ensure!(!stop.load(Ordering::Acquire), "Остановлено");
        thread::sleep(Duration::from_millis(20));
    }
    let left = list(&left);
    ensure!(
        order == Arrange::Close,
        "Windows не дала изменить {left}. Возможно, размер этого окна не меняется или программа запущена от имени администратора"
    );
    let text = format!(
        "Ещё открыто: {left}. Скорее всего, программа спрашивает, сохранить ли изменения. Посмотри через look и спроси пользователя, сам не выбирай."
    );
    Ok((text, false))
}

#[cfg(not(windows))]
mod imp {
    use super::{Arrange, Frame};

    pub fn frames() -> Vec<Frame> {
        Vec::new()
    }
    pub fn send(_: isize, _: Arrange) {}
    pub fn reached(_: isize, _: Arrange) -> bool {
        false
    }
}

#[cfg(windows)]
mod imp {
    use super::{Arrange, Frame};
    use std::{
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
        path::Path,
    };
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM},
        Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
        System::Threading::{
            OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
            QueryFullProcessImageNameW,
        },
        UI::WindowsAndMessaging::*,
    };

    fn shown(window: HWND) -> bool {
        let mut cloaked = 0_u32;
        // SAFETY: несуществующее окно функции просто не находят, размер переменной передан.
        unsafe {
            let (value, size) = ((&raw mut cloaked).cast(), size_of::<u32>() as u32);
            DwmGetWindowAttribute(window, DWMWA_CLOAKED as u32, value, size);
            IsWindowVisible(window) != 0 && cloaked == 0
        }
    }

    fn title(window: HWND) -> String {
        let mut text = [0_u16; 512];
        // SAFETY: размер буфера передан.
        let size = unsafe { GetWindowTextW(window, text.as_mut_ptr(), text.len() as i32) };
        String::from_utf16_lossy(&text[..size.max(0) as usize])
    }

    fn program(process: u32) -> Option<String> {
        let mut path = [0_u16; 1024];
        let mut size = path.len() as u32;
        // SAFETY: дескриптор закроет владелец, размер буфера передан.
        let read = unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process);
            if handle.is_null() {
                return None;
            }
            let handle = OwnedHandle::from_raw_handle(handle);
            let (process, text) = (handle.as_raw_handle(), path.as_mut_ptr());
            QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, text, &mut size)
        };
        let path = String::from_utf16_lossy(&path[..size as usize]);
        let name = Path::new(&path).file_stem()?.to_string_lossy().to_lowercase();
        (read != 0).then_some(name)
    }

    unsafe extern "system" fn collect(window: HWND, frames: LPARAM) -> i32 {
        // SAFETY: указатель живёт, пока идёт перебор.
        let frames = unsafe { &mut *(frames as *mut Vec<Frame>) };
        let mut process = 0;
        // SAFETY: проверяется окно, которое передала система.
        let (usual, minimized) = unsafe {
            GetWindowThreadProcessId(window, &mut process);
            let small = GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0;
            let usual = GetWindow(window, GW_OWNER).is_null() && window != GetShellWindow() && !small;
            (usual, IsIconic(window) != 0)
        };
        if usual && process != std::process::id() && shown(window) {
            let title = title(window);
            if !title.trim().is_empty() {
                let program = program(process).unwrap_or_default();
                frames.push(Frame { id: window as isize, title, program, minimized });
            }
        }
        1
    }

    /// Чужие окна, какие видно на панели задач, сверху вниз.
    pub fn frames() -> Vec<Frame> {
        let mut frames = Vec::new();
        // SAFETY: перебор заканчивается до возврата из функции.
        unsafe { EnumWindows(Some(collect), &raw mut frames as LPARAM) };
        frames
    }

    pub fn send(id: isize, order: Arrange) {
        let window = id as HWND;
        // SAFETY: несуществующее окно функции просто не находят, ответа чужой программы никто не ждёт.
        unsafe {
            match order {
                Arrange::Minimize if GetForegroundWindow() == window => {
                    ShowWindowAsync(window, SW_MINIMIZE);
                }
                Arrange::Minimize => {
                    ShowWindowAsync(window, SW_SHOWMINNOACTIVE);
                }
                Arrange::Maximize => {
                    ShowWindowAsync(window, SW_MAXIMIZE);
                    SetForegroundWindow(window);
                }
                Arrange::Close => {
                    PostMessageW(window, WM_CLOSE, 0, 0);
                }
            }
        }
    }

    pub fn reached(id: isize, order: Arrange) -> bool {
        let window = id as HWND;
        // SAFETY: функции только спрашивают систему об окне.
        unsafe {
            match order {
                Arrange::Minimize => IsIconic(window) != 0,
                Arrange::Maximize => IsZoomed(window) != 0,
                Arrange::Close => !shown(window),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames() -> Vec<Frame> {
        [
            ("YouTube - Google Chrome", "chrome", false),
            ("chrome.txt – Блокнот", "notepad", false),
            ("Погода - Личный: Microsoft\u{200b} Edge", "msedge", true),
            ("Калькулятор", "applicationframehost", false),
            ("Почта - Google Chrome", "chrome", false),
            ("Steam", "steamwebhelper", true),
        ]
        .into_iter()
        .enumerate()
        .map(|(id, (title, program, minimized))| Frame {
            id: id as isize,
            title: title.into(),
            program: program.into(),
            minimized,
        })
        .collect()
    }

    #[test]
    fn a_window_is_found_by_program_or_title() {
        let frames = frames();
        let found = |name: &str, order| -> Vec<isize> {
            choose(&frames, name, order).unwrap().iter().map(|f| f.id).collect()
        };
        for (name, ids) in [
            ("Chrome", &[0, 4][..]),
            ("google chrome", &[0, 4]),
            ("chrome.exe", &[0, 4]),
            ("блокнот", &[1]),
            ("Microsoft Edge", &[2]),
            ("calculator", &[3]),
            ("steam", &[5]),
            ("почта", &[4]),
            ("youtube", &[0]),
            ("current", &[0]),
            ("all", &[0, 1, 3, 4]),
        ] {
            assert_eq!(found(name, Arrange::Minimize), ids, "{name}");
        }
        assert_eq!(found("все", Arrange::Maximize).len(), frames.len());
    }

    #[test]
    fn a_missing_window_is_answered_with_what_is_open() {
        let frames = frames();
        let no = |name, order| choose(&frames, name, order).unwrap_err().to_string();
        assert!(no("телеграм", Arrange::Close).contains("«Steam»"));
        assert!(no("tube", Arrange::Close).contains("нет"));
        assert!(no("all", Arrange::Close).contains("Назови программу"));
        assert!(choose(&[], "chrome", Arrange::Minimize).is_err());
    }

    #[test]
    #[cfg(windows)]
    #[ignore = "Interactive Windows, opens and closes Notepad"]
    fn native_windows_are_arranged_by_name() {
        let mut notepad = std::process::Command::new("notepad").spawn().unwrap();
        for _ in 0..100 {
            if !pick(&imp::frames(), "блокнот").is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(200));
        }
        println!("{:#?}", imp::frames());
        for order in [Arrange::Minimize, Arrange::Maximize, Arrange::Minimize, Arrange::Close] {
            let start = std::time::Instant::now();
            let (text, done) = arrange("блокнот", order, &AtomicBool::new(false)).unwrap();
            println!("{text} · {} мс", start.elapsed().as_millis());
            assert!(done);
        }
        assert!(pick(&imp::frames(), "блокнот").is_empty());
        let _ = notepad.kill();
        let _ = notepad.wait();
    }

    #[test]
    #[cfg(windows)]
    #[ignore = "Interactive Windows, opens and closes Explorer and Notepad"]
    fn native_files_and_folders_are_opened() {
        let stop = AtomicBool::new(false);
        let folder = std::env::temp_dir().join(format!("Отчёты, {}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("Итоги года.txt");
        std::fs::write(&file, "1").unwrap();
        for (path, name) in [(&folder, "Отчёты,"), (&file, "Итоги года")] {
            crate::platform::show(path).unwrap();
            println!("{:?}", appeared(name, &stop).unwrap().unwrap());
            assert!(arrange(name, Arrange::Close, &stop).unwrap().1);
        }
        let odd = folder.join("a.нетакого");
        std::fs::write(&odd, "1").unwrap();
        println!("{:?}", crate::platform::show(&odd));
        assert!(crate::platform::show(&folder.join("нет.txt")).is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
