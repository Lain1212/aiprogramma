use super::*;
use crate::{
    chat::{Delta, Reply},
    desk::bench::Bench,
    runtime::{Event, Outbox},
    storage::AppStore,
};
use std::time::Instant;

struct Room {
    hub: Hub,
    out: Outbox,
    data: PathBuf,
}

impl Room {
    fn new() -> Self {
        let data = std::env::temp_dir().join(format!("Помощник {}", uuid::Uuid::new_v4()));
        let mut hub = Hub::open(data.clone(), Bell::default(), Front::default()).unwrap();
        let bench = Bench::new();
        let store = std::mem::replace(&mut hub.desk, bench.desk);
        hub.desk.store = store.store;
        hub.saved = hub.desk.settings.clone();
        Self { hub, out: bench.out, data }
    }

    fn write(&mut self, text: &str) -> Sent {
        self.hub.draft.text = text.into();
        self.hub.send()
    }

}

fn reply(out: &Outbox, text: &str) {
    out.send(Event::Delta(Delta::Text(text.into())));
    out.send(Event::Done(Ok(Reply::default())));
}

fn saved(data: &Path) -> AppStore {
    AppStore::open(data.to_owned()).unwrap()
}

#[test]
fn a_task_is_finished_and_saved_without_a_window() {
    let mut room = Room::new();
    assert_eq!(room.write("привет"), Sent::Begun);
    assert!(room.hub.draft.text.is_empty());
    let id = room.hub.desk.current.id.clone();
    let bell = room.hub.bell.clone();
    room.hub.desk.settings.stay_told = true;
    let Room { hub, out, data } = room;
    let hub = Arc::new(Mutex::new(hub));
    let worker = work(hub.clone(), true).unwrap();
    reply(&out, "Здравствуйте");
    bell.ring();
    let start = Instant::now();
    while !lock(&hub).desk.agent.idle() {
        assert!(start.elapsed() < Duration::from_secs(10), "помощник не работает сам");
        thread::sleep(Duration::from_millis(5));
    }
    bell.finish();
    worker.join().unwrap();
    let chats = saved(&data).load_chats().0;
    let chat = chats.iter().find(|chat| chat.id == id).unwrap();
    assert_eq!(chat.messages.last().unwrap().content, "Здравствуйте");
    assert!(saved(&data).load_settings().stay_told, "настройки без окна тоже сохраняются");
}

#[test]
fn the_user_is_told_once() {
    let mut room = Room::new();
    assert_eq!(room.hub.turn().told, None);
    room.write("сколько будет 2+2");
    assert_eq!(room.hub.turn().told, None);
    reply(&room.out, "Четыре.\n\nЭто просто.");
    let told = Told { title: "Готово", text: "Четыре. Это просто.".into() };
    assert_eq!(room.hub.turn().told, Some(told));
    assert_eq!(room.hub.turn().told, None);
    room.write("а 3+3");
    room.hub.turn();
    room.hub.chosen(Choice::Stop);
    assert_eq!(room.hub.turn().told, None, "о своей остановке человек знает");
}

#[test]
fn nothing_the_user_wrote_is_lost() {
    let mut room = Room::new();
    room.write("первое");
    assert_eq!(room.write("и второе"), Sent::Added);
    room.hub.draft.text = "черновик".into();
    room.hub.halt("Остановлено");
    assert_eq!(room.hub.draft.text, "и второе\nчерновик");
    room.hub.edit(0);
    assert_eq!(room.hub.draft.text, "первое");
    room.hub.new_chat("");
    assert_eq!(room.hub.draft.text, "и второе\nчерновик");
    assert!(room.hub.desk.current.messages.is_empty() && room.hub.desk.chats.len() == 1);
    room.hub.desk.settings.model_path.clear();
    assert_eq!(room.hub.send(), Sent::NoModel);
    assert_eq!(room.hub.draft.text, "и второе\nчерновик");
}

#[test]
fn a_model_that_arrives_during_a_task_does_not_break_it() {
    let mut room = Room::new();
    room.write("долгая задача");
    let kind = Kind::Model(0, 0);
    room.hub.wanted = Some(kind);
    room.hub.jobs.start(kind, |_, _| Ok(Some("новая.gguf".into())));
    room.hub.jobs.start(Kind::Door, |_, _| anyhow::bail!("не вышло"));
    let start = Instant::now();
    while room.hub.jobs.find(|_| true).is_some() && start.elapsed() < Duration::from_secs(10) {
        room.hub.turn();
    }
    assert_eq!(room.hub.desk.settings.model_path, "m.gguf");
    assert!(!room.hub.desk.agent.idle() && room.hub.notice.is_some());
}

#[test]
fn settings_wait_until_the_slider_is_released() {
    let mut room = Room::new();
    room.hub.desk.settings.stay = false;
    room.hub.dragging = true;
    assert!(!room.hub.turn().changed);
    assert!(saved(&room.data).load_settings().stay);
    room.hub.dragging = false;
    assert!(room.hub.turn().changed && !room.hub.turn().changed);
    assert!(!saved(&room.data).load_settings().stay);
}
