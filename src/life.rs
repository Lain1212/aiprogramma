//! Жизнь программы: помощник работает всё время, а окно приходит и уходит.
use crate::{
    app,
    front::{Front, Wish},
    hub::{self, Bell, Hub, Shared},
    paths,
    presence::{self, Choice},
};
use anyhow::{Context, Result};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

pub fn run() -> Result<()> {
    let data = paths::data();
    let (bell, front) = (Bell::default(), Front::default());
    let moved = paths::migrate(&data);
    let mut hub = Hub::open(data.clone(), bell.clone(), front.clone())?;
    match moved {
        Ok(Some(from)) => hub.notice = Some(format!("Чаты и память перенесены из {}", from.display())),
        Err(e) => hub.notice = Some(format!("Старые чаты не перенеслись: {e:#}")),
        Ok(None) => (),
    }
    let stay = hub.desk.settings.stay;
    let hub = Arc::new(Mutex::new(hub));
    settle(&front, &data, &hub);
    front.stay(stay);
    let quiet = presence::quiet();
    let worker = hub::work(hub.clone(), quiet).context("Windows не дала запустить помощника")?;
    if !quiet || !front.stays() {
        front.ask(Wish::Window);
    }
    let shown = show(&hub, &bell, &front, quiet);
    bell.finish();
    let _ = worker.join();
    front.leave();
    shown
}

/// Открывает окно, когда его просят. Заканчивается вместе с программой.
fn show(hub: &Shared, bell: &Bell, front: &Front, mut small: bool) -> Result<()> {
    let trouble = |e: eframe::Error| anyhow::anyhow!("Окно не открылось: {e}");
    loop {
        match front.next() {
            Wish::Exit => return Ok(()),
            Wish::Line => app::open_line(hub, bell, front).map_err(trouble)?,
            Wish::Window => {
                app::open(hub, bell, front, small).map_err(trouble)?;
                small = false;
                if !front.stays() {
                    return Ok(());
                }
                hub::lock(hub).stayed();
            }
        }
    }
}

fn settle(front: &Front, home: &Path, hub: &Shared) {
    let (asked, told, door) = (hub.clone(), hub.clone(), front.clone());
    let menu = move || {
        let hub = hub::lock(&asked);
        let mut menu = vec![(Choice::Open, "Открыть"), (Choice::New, "Новый чат")];
        if !hub.desk.agent.idle() {
            menu.push((Choice::Stop, "Остановить задачу"));
        }
        if !hub.desk.settings.model_path.is_empty() {
            let running = hub.desk.agent.host.running();
            menu.push((Choice::Power, if running { "Выключить модель" } else { "Включить модель" }));
        }
        menu.push((Choice::Exit, "Выйти"));
        menu
    };
    let act = move |choice| {
        if choice == Choice::Exit {
            return door.ask(Wish::Exit);
        }
        hub::lock(&told).chosen(choice);
        if matches!(choice, Choice::Open | Choice::New) {
            door.ask(Wish::Window);
        }
    };
    front.settle(home, menu, act);
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::{
        thread,
        time::{Duration, Instant},
    };
    use windows_sys::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_CLOSE},
    };

    fn wait(what: &str, ready: impl Fn() -> bool) {
        let start = Instant::now();
        while !ready() {
            assert!(start.elapsed() < Duration::from_secs(30), "{what}");
            thread::sleep(Duration::from_millis(20));
        }
        println!("ИТОГ {what}: {} мс", start.elapsed().as_millis());
    }

    fn find(title: &str) -> HWND {
        let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
        // SAFETY: строка завершена нулём.
        unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) }
    }

    fn close() {
        // SAFETY: сообщение уходит в окно этой проверки.
        unsafe { PostMessageW(find(presence::TITLE), WM_CLOSE, 0, 0) };
    }

    /// Закрывает программу, чем бы ни кончилась проверка: иначе главный поток ждал бы вечно.
    struct Leave(Front);

    impl Drop for Leave {
        fn drop(&mut self) {
            self.0.ask(Wish::Exit);
        }
    }

    #[test]
    #[ignore = "Нужен рабочий стол и видеодрайвер"]
    fn native_window_closes_and_comes_back() {
        let data = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let (bell, front) = (Bell::default(), Front::default());
        let hub = Hub::open(data.clone(), bell.clone(), front.clone()).unwrap();
        let hub = Arc::new(Mutex::new(hub));
        settle(&front, &data, &hub);
        front.stay(true);
        assert!(front.stays(), "значок не появился");
        let worker = hub::work(hub.clone(), true).unwrap();
        let (outside, inside) = (front.clone(), hub.clone());
        let user = thread::spawn(move || {
            let _leave = Leave(outside.clone());
            presence::call(&data);
            for round in 1..=3 {
                wait("окно открылось", || outside.opened());
                thread::sleep(Duration::from_secs(1));
                hub::lock(&inside).draft.text = format!("черновик {round}");
                close();
                wait("окно закрылось", || !outside.opened());
                thread::sleep(Duration::from_millis(300));
                assert_eq!(hub::lock(&inside).draft.text, format!("черновик {round}"));
                assert!(hub::lock(&inside).desk.settings.stay_told);
                outside.ask(Wish::Window);
            }
            wait("окно вернулось", || outside.opened());
            let line = || {
                hub::lock(&inside).line = Some(hub::Line::default());
                outside.ask(Wish::Line);
            };
            line();
            wait("строка появилась рядом с окном", || !find(presence::LINE).is_null());
            hub::lock(&inside).close_line();
            outside.repaint();
            wait("строка ушла", || find(presence::LINE).is_null());
            assert!(outside.opened(), "окно осталось");
            close();
            wait("окно закрылось", || !outside.opened());
            line();
            wait("строка появилась без окна", || !find(presence::LINE).is_null());
            assert!(find(presence::TITLE).is_null());
            hub::lock(&inside).expand_line();
            wait("строка стала окном", || !find(presence::TITLE).is_null());
        });
        show(&hub, &bell, &front, false).unwrap();
        user.join().unwrap();
        bell.finish();
        worker.join().unwrap();
    }
}
