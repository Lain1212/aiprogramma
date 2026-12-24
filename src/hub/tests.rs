use super::*;
use crate::{
    agenda::{Order, Power, When},
    chat::{Delta, Reply},
    desk::bench::Bench,
    phone::Reach,
    runtime::{Event, Outbox},
    storage::{AppStore, ToolCall},
};
use serde_json::Value;
use std::time::Instant;

struct Room {
    hub: Hub,
    out: Outbox,
    data: PathBuf,
    asked: Box<dyn Fn() -> Option<Value>>,
}

impl Room {
    fn new() -> Self {
        let data = std::env::temp_dir().join(format!("Помощник {}", uuid::Uuid::new_v4()));
        let mut hub = Hub::open(data.clone(), Bell::default(), Front::default()).unwrap();
        let bench = Bench::new();
        let store = std::mem::replace(&mut hub.desk, bench.desk);
        hub.desk.store = store.store;
        hub.saved = hub.desk.settings.clone();
        Self { hub, out: bench.out, data, asked: bench.asked }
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
    let Room { hub, out, data, asked } = room;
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
    assert!(asked().is_some(), "модель спросили");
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
    room.out.send(Event::Delta(Delta::Text("Отвечаю".into())));
    room.hub.turn();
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
fn a_question_about_a_selection_gets_its_own_chat() {
    let mut room = Room::new();
    let grabbed = Grabbed { text: "Hello".into(), program: "Почта".into(), window: 7, ..Grabbed::default() };
    room.hub.call_line(grabbed.clone());
    room.hub.ask_line("переведи");
    let chat = room.hub.line.as_ref().unwrap().chat.clone().unwrap();
    assert!(room.hub.line_works() && chat != room.hub.desk.current.id);
    let asked = room.hub.desk.chat(&chat).unwrap().messages[0].clone();
    assert!(asked.quick && asked.content.starts_with("переведи") && asked.content.ends_with("«Почта»:\nHello"));
    room.hub.turn();
    reply(&room.out, "Привет");
    assert_eq!(room.hub.turn().told, None, "ответ уже перед глазами");
    assert_eq!(room.hub.line_answer().unwrap().content, "Привет");
    room.hub.ask_line("а теперь на французский");
    assert!(room.hub.line_works());
    room.hub.stop_line();
    room.hub.expand_line();
    assert!(room.hub.line.is_none() && room.hub.desk.current.id == chat);
    room.hub.call_line(grabbed);
    room.hub.call_line(Grabbed::default());
    assert!(room.hub.line.is_none(), "второе нажатие убирает строку");
}

#[test]
fn the_schedule_starts_a_task_and_a_reminder_does_not_wait_for_it() {
    let mut room = Room::new();
    room.write("привет");
    reply(&room.out, "Здравствуйте");
    room.hub.turn();
    let from = room.hub.desk.current.id.clone();
    let now = chrono::Local::now();
    let order = |what: &str, remind, when| Order { what: what.into(), remind, when, then: None, spoken: String::new() };
    let soon = |seconds| When::Once((now - chrono::Duration::seconds(seconds)).into());
    let agenda = &mut room.hub.desk.agent.agenda;
    agenda.add(order("собрать новости", false, soon(1)), &from, true, now).unwrap();
    agenda.add(order("чайник", true, soon(1)), &from, true, now).unwrap();
    room.hub.turn();
    assert_eq!(room.hub.plans.cards.len(), 1);
    assert!(room.hub.desk.current.messages.last().unwrap().content.contains("чайник"));
    let chat = room.hub.desk.agent.chat_id.clone();
    assert!(chat != from && !room.hub.desk.agent.idle());
    assert!(room.hub.desk.agent.agenda.plans().is_empty());
    reply(&room.out, "Новостей нет");
    assert_eq!(room.hub.turn().told.unwrap().text, "Новостей нет");
    assert!(room.hub.desk.agent.agenda.running().is_none());
    room.hub.snooze(0);
    assert!(room.hub.plans.cards.is_empty() && room.hub.desk.agent.agenda.plans().len() == 1);
}

#[test]
fn the_same_reminder_has_one_card() {
    let mut room = Room::new();
    let now = chrono::Local::now();
    for (ago, what) in [(3, "проверить загрузку"), (2, "проверить загрузку"), (1, "чайник")] {
        let when = When::Once((now - chrono::Duration::seconds(ago)).into());
        let order = Order { what: what.into(), remind: true, when, then: None, spoken: String::new() };
        room.hub.desk.agent.agenda.add(order, "", true, now).unwrap();
    }
    room.hub.turn();
    let cards: Vec<_> = room.hub.plans.cards.iter().map(|card| card.text.as_str()).collect();
    assert_eq!(cards, ["проверить загрузку", "чайник"]);
}

#[test]
fn a_check_is_quiet_until_it_is_met_and_then_the_computer_may_leave() {
    let mut room = Room::new();
    let now = chrono::Local::now();
    let when = When::Check(5);
    let order = Order { what: "докачалась ли игра".into(), remind: false, when, then: Some(Power::Off), spoken: String::new() };
    room.hub.desk.agent.agenda.add(order, "", true, now).unwrap();
    room.hub.turn();
    let chat = room.hub.desk.agent.chat_id.clone();
    reply(&room.out, "Ещё нет");
    assert_eq!(room.hub.turn().told, None);
    assert!(room.hub.desk.agent.idle() && room.hub.plans.leaving.is_none());
    let plan = room.hub.desk.agent.agenda.plans()[0].clone();
    assert_eq!((plan.chat.as_str(), plan.runs, plan.on), (chat.as_str(), 1, true));
}

#[test]
fn a_met_check_ends_and_leaves_a_minute_to_change_your_mind() {
    let mut room = Room::new();
    let when = When::Check(5);
    let order = Order { what: "докачалась ли игра".into(), remind: false, when, then: Some(Power::Off), spoken: String::new() };
    room.hub.desk.agent.agenda.add(order, "", true, chrono::Local::now()).unwrap();
    room.hub.turn();
    let call = ToolCall { id: "1".into(), name: "plans".into(), arguments: r#"{"do":"met"}"#.into() };
    room.out.send(Event::Done(Ok(Reply { calls: vec![call], ..Reply::default() })));
    room.hub.turn();
    assert!(room.hub.plans.leaving.is_none(), "помощник ещё не договорил");
    reply(&room.out, "Докачалась");
    room.hub.turn();
    assert!(room.hub.desk.agent.agenda.plans().is_empty());
    let left = room.hub.plans.leaving.unwrap().at - Instant::now();
    assert!(left > Duration::from_secs(50), "{left:?}");
    room.hub.stay();
    room.hub.turn();
    assert!(room.hub.plans.leaving.is_none() && room.hub.jobs.get(Kind::Power).is_none());
}

#[test]
fn a_task_that_did_not_work_out_does_not_turn_the_computer_off() {
    let mut room = Room::new();
    let now = chrono::Local::now();
    let when = When::Once((now - chrono::Duration::seconds(1)).into());
    let order = Order { what: "скачать отчёт".into(), remind: false, when, then: Some(Power::Off), spoken: String::new() };
    room.hub.desk.agent.agenda.add(order, "", true, now).unwrap();
    room.hub.turn();
    let chat = room.hub.desk.agent.chat_id.clone();
    for _ in 0..13 {
        let call = ToolCall { id: uuid::Uuid::new_v4().to_string(), name: "нет_такого".into(), arguments: "{}".into() };
        room.out.send(Event::Done(Ok(Reply { calls: vec![call], ..Reply::default() })));
        room.hub.turn();
    }
    reply(&room.out, "Не вышло");
    room.hub.turn();
    assert!(room.hub.desk.agent.idle() && room.hub.desk.agent.agenda.running().is_none());
    assert!(room.hub.desk.chat(&chat).unwrap().goal.missed && room.hub.plans.leaving.is_none());
}

#[test]
fn the_phone_comes_from_outside_only_while_both_switches_are_on() {
    let mut room = Room::new();
    let mut after = |change: fn(&mut AppSettings), fits: fn(&Reach) -> bool| {
        change(&mut room.hub.desk.settings);
        room.hub.turn();
        let start = Instant::now();
        while !fits(&room.hub.phone.as_ref().unwrap().reach()) {
            assert!(start.elapsed() < Duration::from_secs(10), "{:?}", room.hub.desk.settings);
            thread::sleep(Duration::from_millis(5));
        }
    };
    after(|s| (s.away, s.relay) = (true, "без https".into()), |reach| *reach == Reach::Closed);
    after(|s| s.phone = true, |reach| matches!(reach, Reach::Stuck(_)));
    after(|s| s.away = false, |reach| *reach == Reach::Closed);
    after(|s| s.away = true, |reach| matches!(reach, Reach::Stuck(_)));
    after(|s| s.phone = false, |reach| *reach == Reach::Closed);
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
