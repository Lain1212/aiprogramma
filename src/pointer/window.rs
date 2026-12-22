use super::{
    Flight, LINE, Order, Point,
    draw::{self, Look},
};
use std::{
    ptr::{null, null_mut},
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, POINT, SIZE},
    Graphics::Gdi::*,
    UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
};

const CLASS: *const u16 = windows_sys::w!("LocalPC Pointer");
const FAST: Duration = Duration::from_millis(14);
const CALM: Duration = Duration::from_millis(33);
const STILL: Duration = Duration::from_millis(120);
const WAVE: f32 = 0.5;
const TURN: f32 = 1.3;

fn root(window: HWND) -> HWND {
    // SAFETY: несуществующее окно функция просто не находит.
    unsafe { GetAncestor(window, GA_ROOT) }
}

fn owner(window: HWND) -> u32 {
    let mut id = 0;
    // SAFETY: номер процесса пишется в свою переменную.
    unsafe { GetWindowThreadProcessId(window, &mut id) };
    id
}

/// Окно, над которым рисовать: меню своей программы лежит выше её окна. За краем экрана рисовать нечего.
pub fn above(at: (i32, i32), over: isize) -> Option<isize> {
    let (point, over) = (POINT { x: at.0, y: at.1 }, over as HWND);
    // SAFETY: функции только спрашивают систему о точке.
    let (screen, hit) =
        unsafe { (MonitorFromPoint(point, MONITOR_DEFAULTTONULL), root(WindowFromPoint(point))) };
    let same = !hit.is_null() && !over.is_null() && owner(hit) == owner(over);
    (!screen.is_null()).then_some(if same { hit } else { over } as isize)
}

/// Чужое окно можно вывести вперёд, только пока впереди наше.
pub fn raise(window: isize) {
    // SAFETY: несуществующее окно функции просто не находят.
    unsafe {
        if owner(GetForegroundWindow()) == std::process::id() && window != 0 {
            SetForegroundWindow(window as HWND);
            thread::sleep(Duration::from_millis(150));
        }
    }
}

struct Search {
    process: u32,
    found: HWND,
}

unsafe extern "system" fn main_window(window: HWND, search: LPARAM) -> i32 {
    // SAFETY: указатель живёт, пока идёт перебор.
    let search = unsafe { &mut *(search as *mut Search) };
    // SAFETY: проверяется окно, которое передала система.
    let fits = unsafe {
        IsWindowVisible(window) != 0 && IsIconic(window) == 0 && GetWindow(window, GW_OWNER).is_null()
    };
    if fits && owner(window) == search.process && !shown_page(window).is_null() {
        search.found = window;
    }
    search.found.is_null().into()
}

unsafe extern "system" fn page_window(window: HWND, found: LPARAM) -> i32 {
    let mut name = [0_u16; 40];
    // SAFETY: размер буфера передан, указатель живёт, пока идёт перебор.
    unsafe {
        let size = GetClassNameW(window, name.as_mut_ptr(), name.len() as i32).max(0) as usize;
        let page = String::from_utf16_lossy(&name[..size]) == "Chrome_RenderWidgetHostHWND";
        if page && IsWindowVisible(window) != 0 {
            *(found as *mut HWND) = window;
            return 0;
        }
    }
    1
}

fn shown_page(window: HWND) -> HWND {
    let mut found: HWND = null_mut();
    // SAFETY: перебор заканчивается до возврата из функции.
    unsafe { EnumChildWindows(window, Some(page_window), &raw mut found as LPARAM) };
    found
}

/// Окно браузера и место на экране, где начинается страница.
pub fn page(process: u32) -> Option<(isize, (i32, i32))> {
    let mut search = Search { process, found: null_mut() };
    let mut corner = POINT { x: 0, y: 0 };
    // SAFETY: перебор заканчивается до возврата, точка пишется в свою переменную.
    unsafe {
        EnumWindows(Some(main_window), &raw mut search as LPARAM);
        if search.found.is_null() || ClientToScreen(shown_page(search.found), &mut corner) == 0 {
            return None;
        }
    }
    Some((search.found as isize, (corner.x, corner.y)))
}

pub fn open() -> Option<Sender<Order>> {
    let (line, orders) = mpsc::channel();
    let work = move || {
        if let Some(sheet) = Sheet::new() {
            Scene::new(sheet).play(&orders);
        } else {
            *LINE.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    };
    thread::Builder::new().name("pointer".into()).spawn(work).ok()?;
    Some(line)
}

/// Прозрачное окно, сквозь которое проходят и щелчки, и взгляд.
struct Sheet {
    window: HWND,
    memory: HDC,
    bitmap: HBITMAP,
    bits: *mut u8,
    side: usize,
}

impl Sheet {
    fn new() -> Option<Self> {
        let class = WNDCLASSW {
            lpfnWndProc: Some(DefWindowProcW),
            lpszClassName: CLASS,
            ..WNDCLASSW::default()
        };
        // SAFETY: имя класса живёт всегда, повторная регистрация ничего не меняет.
        unsafe {
            RegisterClassW(&class);
            let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            let none = null_mut();
            let window =
                CreateWindowExW(style, CLASS, null(), WS_POPUP, 0, 0, 1, 1, none, none, none, null());
            let memory = CreateCompatibleDC(null_mut());
            let sheet = Self { window, memory, bitmap: null_mut(), bits: null_mut(), side: 0 };
            (!window.is_null() && !memory.is_null()).then_some(sheet)
        }
    }

    fn scale(&self) -> f32 {
        // SAFETY: окно живо, пока жива эта структура.
        let dpi = unsafe { GetDpiForWindow(self.window) };
        dpi.max(96) as f32 / 96. * 1.1
    }

    fn resize(&mut self, side: usize) -> bool {
        if side == self.side {
            return true;
        }
        let header = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: side as i32,
            biHeight: -(side as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..BITMAPINFOHEADER::default()
        };
        let info = BITMAPINFO { bmiHeader: header, ..BITMAPINFO::default() };
        let mut bits = null_mut();
        // SAFETY: прежняя картинка удаляется только после замены новой.
        unsafe {
            let bitmap =
                CreateDIBSection(self.memory, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                return false;
            }
            SelectObject(self.memory, bitmap);
            DeleteObject(self.bitmap);
            (self.bitmap, self.bits, self.side) = (bitmap, bits.cast(), side);
        }
        true
    }

    fn show(&mut self, look: &Look, at: Point, opacity: f32) {
        let scale = self.scale();
        let side = draw::side(scale);
        if !self.resize(side) {
            return;
        }
        // SAFETY: в картинке ровно side × side точек по четыре байта.
        let bytes = unsafe { std::slice::from_raw_parts_mut(self.bits, side * side * 4) };
        draw::paint(look, scale, bytes);
        let half = side as f32 / 2.;
        let place = POINT { x: (at.0 - half).round() as i32, y: (at.1 - half).round() as i32 };
        let size = SIZE { cx: side as i32, cy: side as i32 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: (opacity.clamp(0., 1.) * 255.) as u8,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let from = POINT { x: 0, y: 0 };
        // SAFETY: все структуры живы на время вызова, картинка выбрана в этот контекст.
        unsafe {
            UpdateLayeredWindow(
                self.window, null_mut(), &place, &size, self.memory, &from, 0, &blend, ULW_ALPHA,
            );
        }
    }

    /// Держится сразу над нужным окном: если его закроют другим, закроется и указатель.
    fn pin(&self, over: isize) {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
        // SAFETY: несуществующее окно функции просто не находят.
        unsafe {
            let next = GetWindow(over as HWND, GW_HWNDPREV);
            if next != self.window {
                let after = if next.is_null() { HWND_TOP } else { next };
                SetWindowPos(self.window, after, 0, 0, 0, 0, flags);
            }
            let mut message = MSG::default();
            while PeekMessageW(&mut message, self.window, 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&message);
            }
        }
    }
}

impl Drop for Sheet {
    fn drop(&mut self) {
        // SAFETY: всё это создано здесь и больше нигде не используется.
        unsafe {
            DestroyWindow(self.window);
            DeleteDC(self.memory);
            DeleteObject(self.bitmap);
        }
    }
}

struct Scene {
    sheet: Sheet,
    at: Point,
    over: isize,
    flight: Option<(Flight, Instant, Sender<()>)>,
    tapped: Option<Instant>,
    trail: Point,
    thinking: bool,
    thought: f32,
    shown: f32,
    hidden: bool,
    leaving: bool,
    began: Instant,
}

impl Scene {
    fn new(sheet: Sheet) -> Self {
        let mut mouse = POINT { x: 0, y: 0 };
        // SAFETY: точка пишется в свою переменную.
        unsafe { GetCursorPos(&mut mouse) };
        Self {
            sheet,
            at: (mouse.x as f32, mouse.y as f32),
            over: 0,
            flight: None,
            tapped: None,
            trail: (0., 0.),
            thinking: false,
            thought: 0.,
            shown: 0.,
            hidden: false,
            leaving: false,
            began: Instant::now(),
        }
    }

    fn obey(&mut self, order: Order) {
        match order {
            Order::Glide { to, over, done } => {
                (self.over, self.leaving, self.thinking) = (over, false, false);
                self.flight = Some((Flight::new(self.at, to), Instant::now(), done));
            }
            Order::Tap => (self.tapped, self.thinking) = (Some(Instant::now()), false),
            Order::Think(on) => self.thinking = on,
            Order::Hide(hidden, done) => {
                self.hidden = hidden;
                self.draw();
                if hidden {
                    // Экран снимают не раньше, чем с него пропадёт указатель.
                    thread::sleep(CALM);
                }
                let _ = done.send(());
            }
            Order::Rest => (self.leaving, self.thinking) = (true, false),
        }
    }

    fn step(&mut self, passed: f32) {
        let old = self.at;
        if let Some((flight, start, done)) = &self.flight {
            let seconds = start.elapsed().as_secs_f32();
            self.at = flight.at(seconds);
            if seconds >= flight.long {
                let _ = done.send(());
                self.flight = None;
            }
        }
        if self.tapped.is_some_and(|start| start.elapsed().as_secs_f32() > WAVE) {
            self.tapped = None;
        }
        let toward = |now: f32, goal: bool, long: f32| {
            let change = passed / long;
            if goal { (now + change).min(1.) } else { (now - change).max(0.) }
        };
        self.shown = toward(self.shown, !self.leaving, 0.18);
        self.thought = toward(self.thought, self.thinking, 0.25);
        let reach = 0.05 / passed.max(0.001);
        let behind = ((old.0 - self.at.0) * reach, (old.1 - self.at.1) * reach);
        let part = (60. / behind.0.hypot(behind.1).max(1.)).min(1.);
        self.trail = (
            self.trail.0 * 0.5 + behind.0 * part * 0.5,
            self.trail.1 * 0.5 + behind.1 * part * 0.5,
        );
    }

    fn draw(&mut self) {
        let turn = self.began.elapsed().as_secs_f32() / TURN;
        let look = Look {
            trail: self.trail,
            thought: (turn.fract(), self.thought),
            tap: self.tapped.map(|start| (start.elapsed().as_secs_f32() / WAVE).min(1.)),
        };
        let opacity = if self.hidden { 0. } else { self.shown };
        self.sheet.show(&look, self.at, opacity);
    }

    fn pace(&self) -> Duration {
        let moving = self.flight.is_some()
            || self.tapped.is_some()
            || self.trail.0.hypot(self.trail.1) > 1.
            || (self.shown < 1. && !self.leaving)
            || self.leaving;
        let changing = self.thinking || self.thought > 0.;
        if moving { FAST } else if changing { CALM } else { STILL }
    }

    fn play(mut self, orders: &Receiver<Order>) {
        let (mut last, mut pinned) = (Instant::now(), None::<Instant>);
        loop {
            let pace = self.pace();
            match orders.recv_timeout(pace) {
                Ok(order) => {
                    if matches!(order, Order::Glide { .. }) {
                        pinned = None;
                    }
                    self.obey(order);
                }
                Err(RecvTimeoutError::Timeout) => (),
                Err(RecvTimeoutError::Disconnected) => break,
            }
            let passed = last.elapsed().as_secs_f32().min(0.05);
            last = Instant::now();
            self.step(passed);
            if pinned.is_none_or(|at| at.elapsed() > STILL) {
                self.sheet.pin(self.over);
                pinned = Some(Instant::now());
            }
            // Неподвижный указатель перерисовывать незачем.
            if pace != STILL || self.pace() != STILL {
                self.draw();
            }
            if self.leaving && self.shown <= 0. {
                let mut line = LINE.lock().unwrap_or_else(|e| e.into_inner());
                match orders.try_recv() {
                    Ok(order) => {
                        drop(line);
                        self.obey(order);
                    }
                    Err(_) => {
                        *line = None;
                        break;
                    }
                }
            }
        }
    }
}
