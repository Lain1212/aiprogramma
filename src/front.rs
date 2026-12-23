//! Что сейчас перед пользователем: окно или только значок у часов.
//! Помощник работает и без окна, поэтому окно можно закрыть и открыть снова.
use crate::presence::{self, Choice, Tray, Waiter};
use std::{
    collections::VecDeque,
    path::Path,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wish {
    Window,
    Line,
    Exit,
}

/// Что открыто: большое окно или строка поверх чужой программы.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Window,
    Line,
}

/// То, что открыто на экране.
pub trait Screen: Send + Sync {
    fn repaint(&self);
    fn close(&self);
    /// Привлекает внимание, если смотрят в другую программу.
    fn flash(&self);
}

#[derive(Clone, Default)]
pub struct Front(Arc<Inner>);

#[derive(Default)]
struct Inner {
    wishes: Mutex<VecDeque<Wish>>,
    screen: Mutex<Option<(Shape, Box<dyn Screen>)>>,
    tray: Mutex<Option<Tray>>,
    waiter: Waiter,
}

/// Пока жив, окно считается открытым.
pub struct Opened(Front);

impl Drop for Opened {
    fn drop(&mut self) {
        *lock(&self.0.0.screen) = None;
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Front {
    /// Просит с любого потока. Окно, которое уже открыто, просто выйдет вперёд.
    pub fn ask(&self, wish: Wish) {
        // Замок держится до конца: иначе окно успело бы открыться и не узнать о просьбе.
        let screen = lock(&self.0.screen);
        if let Some((shape, screen)) = &*screen {
            match (wish, shape) {
                (Wish::Window, Shape::Window) => return presence::raise(),
                // Строка сама появится рядом с окном или уже на экране.
                (Wish::Line, _) => return screen.repaint(),
                (Wish::Window, Shape::Line) | (Wish::Exit, _) => screen.close(),
            }
        }
        lock(&self.0.wishes).push_back(wish);
        self.0.waiter.wake();
    }

    /// Главный поток ждёт здесь, пока окна нет.
    pub fn next(&self) -> Wish {
        self.0.waiter.here();
        loop {
            if let Some(wish) = lock(&self.0.wishes).pop_front() {
                return wish;
            }
            self.0.waiter.wait();
        }
    }

    pub fn open(&self, shape: Shape, screen: impl Screen + 'static) -> Opened {
        let mut place = lock(&self.0.screen);
        let done = |wish: &Wish| *wish == Wish::Line || (*wish == Wish::Window && shape == Shape::Window);
        let mut wishes = lock(&self.0.wishes);
        wishes.retain(|wish| !done(wish));
        // Пока оно открывалось, попросили другое: выйти или большое окно вместо строки.
        if !wishes.is_empty() {
            screen.close();
        }
        *place = Some((shape, Box::new(screen)));
        Opened(self.clone())
    }

    pub fn opened(&self) -> bool {
        lock(&self.0.screen).is_some()
    }

    pub fn repaint(&self) {
        if let Some((_, screen)) = &*lock(&self.0.screen) {
            screen.repaint();
        }
    }

    /// Сообщает, что помощник закончил или спрашивает.
    pub fn tell(&self, title: &str, text: &str) {
        match (&*lock(&self.0.screen), &*lock(&self.0.tray)) {
            (Some((Shape::Window, screen)), _) => screen.flash(),
            (_, Some(tray)) => tray.tell(title, text),
            (_, None) => (),
        }
    }

    /// То, что нельзя пропустить: подсказка у часов появится, даже если окно открыто.
    pub fn announce(&self, title: &str, text: &str) {
        if let Some((_, screen)) = &*lock(&self.0.screen) {
            screen.flash();
        }
        if let Some(tray) = &*lock(&self.0.tray) {
            tray.tell(title, text);
        }
    }

    /// Поселяет программу у часов. `menu` спрашивают каждый раз, когда открывают меню.
    pub fn settle(
        &self,
        home: &Path,
        menu: impl Fn() -> Vec<(Choice, &'static str)> + Send + 'static,
        act: impl Fn(Choice) + Send + 'static,
    ) {
        *lock(&self.0.tray) = Tray::new(home, menu, act);
    }

    /// Показывает или прячет значок у часов.
    pub fn stay(&self, on: bool) {
        if let Some(tray) = &*lock(&self.0.tray) {
            tray.show(on);
        }
    }

    /// Программа останется у часов, если закрыть окно.
    pub fn stays(&self) -> bool {
        lock(&self.0.tray).as_ref().is_some_and(Tray::shown)
    }

    pub fn leave(&self) {
        *lock(&self.0.tray) = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        thread,
        time::Duration,
    };

    #[derive(Clone, Default)]
    struct Fake(Arc<[AtomicUsize; 3]>);

    impl Screen for Fake {
        fn repaint(&self) {
            self.0[0].fetch_add(1, Ordering::Relaxed);
        }
        fn close(&self) {
            self.0[1].fetch_add(1, Ordering::Relaxed);
        }
        fn flash(&self) {
            self.0[2].fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn the_window_comes_and_goes_while_the_program_lives() {
        let front = Front::default();
        front.ask(Wish::Window);
        front.ask(Wish::Window);
        assert_eq!(front.next(), Wish::Window);
        let fake = Fake::default();
        let opened = front.open(Shape::Window, fake.clone());
        front.repaint();
        front.tell("Готово", "");
        front.ask(Wish::Exit);
        let count = |i: usize| fake.0[i].load(Ordering::Relaxed);
        assert_eq!((count(0), count(1), count(2)), (1, 1, 1));
        drop(opened);
        assert!(!front.opened() && !front.stays());
        assert_eq!(front.next(), Wish::Exit, "вторая просьба открыть окно уже исполнена");

        let later = front.clone();
        let asker = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            later.ask(Wish::Window);
        });
        assert_eq!(front.next(), Wish::Window);
        asker.join().unwrap();
    }

    #[test]
    fn a_wish_made_while_the_window_opens_is_not_lost() {
        for (first, shape, then, closes) in [
            (Wish::Window, Shape::Window, Wish::Exit, 1),
            (Wish::Window, Shape::Window, Wish::Window, 0),
            (Wish::Line, Shape::Line, Wish::Window, 1),
            (Wish::Line, Shape::Line, Wish::Exit, 1),
        ] {
            let front = Front::default();
            front.ask(first);
            assert_eq!(front.next(), first);
            front.ask(then);
            let fake = Fake::default();
            let _opened = front.open(shape, fake.clone());
            assert_eq!(fake.0[1].load(Ordering::Relaxed), closes, "{shape:?}, потом {then:?}");
        }
    }

    #[test]
    fn the_line_gives_way_to_the_window() {
        let front = Front::default();
        front.ask(Wish::Line);
        assert_eq!(front.next(), Wish::Line);
        let fake = Fake::default();
        let opened = front.open(Shape::Line, fake.clone());
        front.ask(Wish::Line);
        front.ask(Wish::Window);
        assert_eq!(fake.0[1].load(Ordering::Relaxed), 1, "строка уступает место");
        drop(opened);
        assert_eq!(front.next(), Wish::Window);
        let _opened = front.open(Shape::Window, fake.clone());
        front.ask(Wish::Line);
        assert_eq!(fake.0[0].load(Ordering::Relaxed), 2, "строка появится рядом с окном");
        assert!(lock(&front.0.wishes).is_empty());
    }
}
