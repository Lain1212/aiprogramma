//! Значок у часов и скрытое окно, через которое вторая копия программы зовёт первую.
use std::{
    cell::OnceCell,
    path::Path,
    ptr::{null, null_mut},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{Shell::*, WindowsAndMessaging::*},
};

use super::{Choice, TITLE, imp::wide};

const CLASS: *const u16 = windows_sys::w!("LocalPC Agent Tray");
const ICON: u32 = WM_APP + 1;
const CALL: u32 = WM_APP + 2;
const TOUCHED: u32 = NIN_SELECT | NINF_KEY;

struct State {
    menu: Box<dyn Fn() -> Vec<(Choice, &'static str)>>,
    act: Box<dyn Fn(Choice)>,
    shown: Arc<AtomicBool>,
    /// Проводник перезапустился, и значок нужно поставить снова.
    reborn: u32,
}

thread_local! {
    static STATE: OnceCell<State> = const { OnceCell::new() };
}

pub struct Tray {
    window: isize,
    shown: Arc<AtomicBool>,
}

fn copy<const N: usize>(text: &str) -> [u16; N] {
    let mut out = [0; N];
    let mut end = 0;
    for letter in text.chars() {
        let mut pair = [0; 2];
        let units = letter.encode_utf16(&mut pair);
        if end + units.len() >= N {
            break;
        }
        out[end..end + units.len()].copy_from_slice(units);
        end += units.len();
    }
    out
}

fn picture() -> HICON {
    // SAFETY: значок либо из самой программы, либо системный; оба живут до её конца.
    unsafe {
        let size = GetSystemMetrics(SM_CXSMICON);
        let own = LoadImageW(GetModuleHandleW(null()), 1 as _, IMAGE_ICON, size, size, LR_SHARED);
        if own.is_null() { LoadIconW(null_mut(), IDI_APPLICATION) } else { own }
    }
}

fn data(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        ..NOTIFYICONDATAW::default()
    }
}

fn put(window: HWND) -> bool {
    let mut icon = NOTIFYICONDATAW {
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
        uCallbackMessage: ICON,
        hIcon: picture(),
        szTip: copy(TITLE),
        ..data(window)
    };
    icon.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    // SAFETY: структура заполнена и живёт до конца вызовов.
    unsafe {
        let put = Shell_NotifyIconW(NIM_ADD, &icon) != 0;
        put && Shell_NotifyIconW(NIM_SETVERSION, &icon) != 0
    }
}

fn ask(window: HWND, state: &State, at: (i32, i32)) {
    let entries = (state.menu)();
    // SAFETY: меню создаётся и удаляется здесь. Окно должно быть впереди, иначе меню не закроется само.
    let chosen = unsafe {
        let menu = CreatePopupMenu();
        for (index, (choice, text)) in entries.iter().enumerate() {
            if *choice == Choice::Exit {
                AppendMenuW(menu, MF_SEPARATOR, 0, null());
            }
            AppendMenuW(menu, MF_STRING, index + 1, wide(text).as_ptr());
        }
        SetForegroundWindow(window);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
        let chosen = TrackPopupMenu(menu, flags, at.0, at.1, 0, window, null());
        PostMessageW(window, WM_NULL, 0, 0);
        DestroyMenu(menu);
        chosen
    };
    if let Some((choice, _)) = (chosen as usize).checked_sub(1).and_then(|index| entries.get(index)) {
        (state.act)(*choice);
    }
}

fn low(value: isize) -> i32 {
    i32::from(value as u16 as i16)
}

fn heard(state: &State, window: HWND, message: u32, w: WPARAM, l: LPARAM) -> bool {
    match message {
        ICON => match low(l) as u32 {
            NIN_SELECT | TOUCHED | NIN_BALLOONUSERCLICK => (state.act)(Choice::Open),
            WM_CONTEXTMENU => ask(window, state, (low(w as isize), low(w as isize >> 16))),
            _ => (),
        },
        CALL => (state.act)(Choice::Open),
        _ if message == state.reborn => {
            if state.shown.load(Ordering::Acquire) {
                put(window);
            }
        }
        _ => return false,
    }
    true
}

unsafe extern "system" fn listen(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let mine = STATE.with(|state| state.get().is_some_and(|s| heard(s, window, message, w, l)));
    if mine {
        return 0;
    }
    // SAFETY: остальное Windows обрабатывает сама.
    unsafe {
        if message == WM_DESTROY {
            Shell_NotifyIconW(NIM_DELETE, &data(window));
            PostQuitMessage(0);
        }
        DefWindowProcW(window, message, w, l)
    }
}

impl Tray {
    /// `home` отличает эту копию программы от лежащих в других папках.
    pub fn new(
        home: &Path,
        menu: impl Fn() -> Vec<(Choice, &'static str)> + Send + 'static,
        act: impl Fn(Choice) + Send + 'static,
    ) -> Option<Self> {
        let shown = Arc::<AtomicBool>::default();
        let (tx, rx) = mpsc::channel();
        let (name, seen) = (wide(&home.to_string_lossy()), shown.clone());
        let work = move || {
            let class = WNDCLASSW {
                lpfnWndProc: Some(listen),
                lpszClassName: CLASS,
                ..WNDCLASSW::default()
            };
            // SAFETY: окно и его сообщения принадлежат этому потоку, строки живут до конца вызовов.
            unsafe {
                let reborn = RegisterWindowMessageW(windows_sys::w!("TaskbarCreated"));
                let state = State { menu: Box::new(menu), act: Box::new(act), shown: seen, reborn };
                STATE.with(|place| _ = place.set(state));
                RegisterClassW(&class);
                let window = CreateWindowExW(
                    WS_EX_TOOLWINDOW, CLASS, name.as_ptr(), WS_POPUP,
                    0, 0, 0, 0, null_mut(), null_mut(), null_mut(), null(),
                );
                let _ = tx.send(window as isize);
                let mut message = MSG::default();
                while !window.is_null() && GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        };
        thread::Builder::new().name("tray".into()).spawn(work).ok()?;
        let window = rx.recv().ok().filter(|window| *window != 0)?;
        Some(Self { window, shown })
    }

    pub fn show(&self, on: bool) {
        let window = self.window as HWND;
        if on == self.shown.load(Ordering::Acquire) {
            return;
        }
        // SAFETY: значок ставят и убирают с любого потока.
        let there = if on { put(window) } else { unsafe { Shell_NotifyIconW(NIM_DELETE, &data(window)) == 0 } };
        self.shown.store(there, Ordering::Release);
    }

    pub fn shown(&self) -> bool {
        self.shown.load(Ordering::Acquire)
    }

    pub fn tell(&self, title: &str, text: &str) {
        let note = NOTIFYICONDATAW {
            uFlags: NIF_INFO,
            dwInfoFlags: NIIF_NONE | NIIF_RESPECT_QUIET_TIME,
            szInfoTitle: copy(title),
            szInfo: copy(text),
            ..data(self.window as HWND)
        };
        // SAFETY: структура заполнена и живёт до конца вызова.
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &note) };
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        // SAFETY: окно закрывает свой же поток, получив сообщение.
        unsafe { PostMessageW(self.window as HWND, WM_CLOSE, 0, 0) };
    }
}

/// Просит уже запущенную копию показаться.
pub fn call(home: &Path) {
    let name = wide(&home.to_string_lossy());
    // SAFETY: строки завершены нулём и живут до конца вызовов.
    unsafe {
        let window = FindWindowW(CLASS, name.as_ptr());
        if !window.is_null() {
            let mut process = 0;
            GetWindowThreadProcessId(window, &mut process);
            AllowSetForegroundWindow(process);
            PostMessageW(window, CALL, 0, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn long_words_are_cut_between_letters() {
        let short: [u16; 4] = copy("аб");
        assert_eq!(short, ['а' as u16, 'б' as u16, 0, 0]);
        let cut: [u16; 4] = copy("аб😀");
        assert_eq!(cut[2..], [0, 0]);
    }

    #[test]
    fn the_second_copy_wakes_the_first() {
        let home = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let (tx, rx) = mpsc::channel();
        let tray = Tray::new(&home, Vec::new, move |choice| tx.send(choice).unwrap()).unwrap();
        call(&home.join("другая папка"));
        call(&home);
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(Choice::Open));
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err() && !tray.shown());
    }

    #[test]
    #[ignore = "Нужна панель задач"]
    fn native_icon_near_the_clock_answers() {
        let home = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let (tx, rx) = mpsc::channel();
        let tray = Tray::new(&home, Vec::new, move |choice| tx.send(choice).unwrap()).unwrap();
        tray.show(true);
        assert!(tray.shown(), "значок не появился");
        tray.tell("Готово", "Проверка подсказки");
        // SAFETY: сообщение уходит в своё окно.
        unsafe { PostMessageW(tray.window as HWND, ICON, 0, NIN_SELECT as LPARAM) };
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(Choice::Open));
        tray.show(false);
        assert!(!tray.shown());
    }
}
