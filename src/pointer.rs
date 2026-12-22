//! Указатель помощника. Программы и сайты нажимаются в фоне, настоящая мышь остаётся у пользователя,
//! а этот указатель показывает, куда помощник идёт, что нажимает и что он думает.
mod draw;
#[cfg(windows)]
mod window;

use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Sender},
};
use std::time::Duration;

type Point = (f32, f32);

const LONGEST: Duration = Duration::from_millis(900);
static ALLOWED: AtomicBool = AtomicBool::new(false);
static FRESH: AtomicBool = AtomicBool::new(false);
static LINE: Mutex<Option<Sender<Order>>> = Mutex::new(None);

enum Order {
    Glide { to: Point, over: isize, done: Sender<()> },
    Tap,
    Think(bool),
    Hide(bool, Sender<()>),
    Rest,
}

/// Начало задачи. Окно, с которым помощник станет работать, один раз выйдет вперёд.
pub fn begin(allowed: bool) {
    ALLOWED.store(allowed, Ordering::Release);
    FRESH.store(allowed, Ordering::Release);
}

pub fn wanted() -> bool {
    cfg!(windows) && ALLOWED.load(Ordering::Acquire)
}

fn send(order: Order) -> bool {
    let line = LINE.lock().unwrap_or_else(|e| e.into_inner());
    line.as_ref().is_some_and(|line| line.send(order).is_ok())
}

/// Волна от нажатия.
pub fn tap() {
    send(Order::Tap);
}

pub fn think(on: bool) {
    send(Order::Think(on));
}

/// Конец задачи: указатель растворяется.
pub fn rest() {
    FRESH.store(false, Ordering::Release);
    send(Order::Rest);
}

/// Убирает указатель, пока снимается экран: модели он только мешает.
pub fn aside<T>(work: impl FnOnce() -> T) -> T {
    let hide = |hidden| {
        let (done, wait) = mpsc::channel();
        if send(Order::Hide(hidden, done)) {
            let _ = wait.recv_timeout(LONGEST);
        }
    };
    hide(true);
    let result = work();
    hide(false);
    result
}

/// Ведёт указатель к точке экрана и ждёт, пока он долетит.
pub fn glide(to: (i32, i32), over: isize) {
    if let Some(wait) = follow(to, over) {
        let _ = wait.recv_timeout(LONGEST);
    }
}

/// То же, но без ожидания.
pub fn follow(to: (i32, i32), over: isize) -> Option<mpsc::Receiver<()>> {
    if !wanted() {
        return None;
    }
    #[cfg(windows)]
    {
        let over = window::above(to, over)?;
        let (done, wait) = mpsc::channel();
        let order = Order::Glide { to: (to.0 as f32, to.1 as f32), over, done };
        let mut line = LINE.lock().unwrap_or_else(|e| e.into_inner());
        if line.is_none() {
            *line = window::open();
        }
        if line.as_ref()?.send(order).is_err() {
            *line = None;
            return None;
        }
        Some(wait)
    }
    #[cfg(not(windows))]
    {
        let _ = (to, over);
        None
    }
}

/// Выводит окно вперёд при первом действии задачи, если сейчас впереди само приложение.
pub fn present(window: isize) {
    if wanted() && FRESH.swap(false, Ordering::AcqRel) {
        #[cfg(windows)]
        window::raise(window);
        #[cfg(not(windows))]
        let _ = window;
    }
}

/// Окно программы и место на экране, где начинается страница.
#[cfg(windows)]
pub use window::page;
#[cfg(not(windows))]
pub fn page(_: u32) -> Option<(isize, (i32, i32))> {
    None
}

/// Снимает экран в файл и считает на нём точки цвета указателя.
#[cfg(test)]
pub fn screen(name: &str) -> usize {
    let path = std::env::current_dir().unwrap().join(format!("screen-{name}.png"));
    let script = format!(
        "Add-Type -AssemblyName System.Drawing,System.Windows.Forms;\
         $b=[Windows.Forms.Screen]::PrimaryScreen.Bounds;$p=[Drawing.Bitmap]::new($b.Width,$b.Height);\
         [Drawing.Graphics]::FromImage($p).CopyFromScreen(0,0,0,0,$p.Size);$p.Save('{}')",
        path.display()
    );
    // Видимая консоль закрыла бы указатель.
    let quiet = crate::platform::Process::spawn(&mut crate::platform::shell(&script));
    assert!(quiet.unwrap().child.wait().unwrap().success());
    let picture = image::open(path).unwrap().to_rgb8();
    let violet = |p: &&image::Rgb<u8>| p[2] > 200 && (80..170).contains(&p[0]) && p[1] < 110;
    picture.pixels().filter(violet).count()
}

/// Полёт от точки к точке по лёгкой дуге.
struct Flight {
    from: Point,
    bend: Point,
    to: Point,
    long: f32,
}

impl Flight {
    fn new(from: Point, to: Point) -> Self {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let far = dx.hypot(dy);
        let side = if dx < 0. { -1. } else { 1. };
        let arc = (far * 0.12).min(90.) * side / far.max(1.);
        let bend = ((from.0 + to.0) / 2. + dy * arc, (from.1 + to.1) / 2. - dx * arc);
        let long = (0.16 + 0.1 * (1. + far / 40.).log2()).min(0.6);
        Self { from, bend, to, long }
    }

    fn at(&self, seconds: f32) -> Point {
        let t = (seconds / self.long).clamp(0., 1.);
        let t = t * t * t * (10. - 15. * t + 6. * t * t);
        let (a, b, c) = ((1. - t) * (1. - t), 2. * t * (1. - t), t * t);
        (
            a * self.from.0 + b * self.bend.0 + c * self.to.0,
            a * self.from.1 + b * self.bend.1 + c * self.to.1,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flight_ends_exactly_at_the_target() {
        for to in [(900., 400.), (-300., 20.), (0., 0.), (3., -2.)] {
            let flight = Flight::new((10., 10.), to);
            assert_eq!(flight.at(0.), (10., 10.));
            let (x, y) = flight.at(flight.long);
            assert!((x - to.0).abs() < 0.01 && (y - to.1).abs() < 0.01);
            assert!(flight.long >= 0.16 && flight.long <= 0.6);
            let left = |part: f32| {
                let (x, y) = flight.at(flight.long * part);
                (x - to.0).hypot(y - to.1)
            };
            assert!(left(0.25) + 0.01 >= left(0.5) && left(0.5) + 0.01 >= left(0.75));
        }
    }

    #[test]
    fn nothing_is_shown_without_permission() {
        assert!(!send(Order::Tap));
        assert_eq!(aside(|| 5), 5);
    }
}
