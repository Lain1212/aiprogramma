use super::{
    goal::{asks, last},
    *,
};
use crate::{agenda::Agenda, agent::album::tests::screen as drawing};
use std::sync::mpsc::{Receiver, Sender};

const FRAME: &str = "window_id=7 game.exe \"Космос\"\nЧто внутри окна, видно только на снимке.";

struct Game {
    b: Bench,
    asked: Receiver<computer::Request>,
    done: Sender<computer::Event>,
}

impl Game {
    fn open() -> Self {
        let mut b = Bench::new(Mode::Auto);
        let (computer, asked, done) = Computer::fake();
        b.agent.computer = computer;
        b.agent.agenda = Agenda::open(b.dir.join("agenda.json"));
        b.say("Зайди в игру");
        b.call("open_app", json!({"name":"блокнот"}));
        let mut game = Self { b, asked, done };
        assert!(matches!(game.wish(), DesktopAction::Launch { .. }));
        game.show(0);
        game
    }

    fn wish(&mut self) -> DesktopAction {
        let start = Instant::now();
        loop {
            self.b.tick();
            if let Ok(request) = self.asked.try_recv() {
                return request.action;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "{:?}", self.b.agent.state);
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn show(&mut self, bar: u32) -> Value {
        let seen = Observation { image: Some(drawing(bar, false)), window: Some(7), ..screen(FRAME) };
        self.done.send(computer::Event::Done(seen)).unwrap();
        self.after()
    }

    fn after(&mut self) -> Value {
        loop {
            let body = self.b.next_request();
            if !asks(&body, "notes") {
                return body;
            }
            self.b.reply(&json!({"notes":["Игра загружается"]}).to_string());
        }
    }

    fn rest(&mut self) {
        self.b.call("wait", json!({"seconds":60}));
        assert!(matches!(&self.b.agent.state, State::Working(title) if title == "Жду 1 мин"), "{:?}", self.b.agent.state);
        self.b.agent.cancel.store(true, Ordering::Release);
        assert!(matches!(self.wish(), DesktopAction::Inspect { window_id: Some(7) }));
    }

    fn turned(&self) -> bool {
        self.b.chat.messages.iter().any(|m| m.notice.is_some())
    }
}

#[test]
fn waiting_shows_the_window_and_goes_on_while_it_changes() {
    let mut game = Game::open();
    for part in 1..=14 {
        game.rest();
        game.show(part * 60);
        let shown = game.b.chat.messages.iter().rfind(|m| m.role == Role::Tool).unwrap();
        assert!(shown.content.starts_with("Прошло 0 с.\nwindow_id=7") && shown.images.len() == 1, "{}", shown.content);
        assert_eq!(shown.tool.as_ref().unwrap().title, "Жду 1 мин");
    }
    assert!(!game.turned(), "картинка менялась, это не хождение по кругу");
    let turned = (0..12).position(|_| {
        game.rest();
        game.show(840);
        game.turned()
    });
    assert!(turned.is_some_and(|at| at >= 8), "{turned:?}");
}

#[test]
fn looking_at_a_drawn_window_counts_its_pictures() {
    let mut game = Game::open();
    let mut look = |bar| {
        game.b.call("look", json!({"picture":true}));
        game.wish();
        game.show(bar);
        game.turned()
    };
    assert!((1..=14).all(|part| !look(part * 60)));
    assert!((0..10).any(|_| look(840)));
}

#[test]
fn a_message_ends_the_waiting_and_the_answer_is_kept() {
    let mut b = Bench::new(Mode::Auto);
    b.say("Создай восемь файлов");
    for i in 0..6 {
        b.call("write_file", json!({"path":format!("{i}.txt"),"content":"1"}));
        b.next_request();
    }
    b.call("wait", json!({"seconds":600}));
    b.with(|a, c, e| a.add(c, e, "Чё ты делаешь? Могу помочь?", Vec::new()));
    let start = Instant::now();
    let body = b.next_request();
    assert!(start.elapsed() < Duration::from_secs(5));
    assert!(last(&body).contains("Могу помочь?") && last(&body).contains("сначала ответь"), "{}", last(&body));
    assert_eq!(b.results().last().unwrap().1, "Прошло 0 с.");
    b.verdict("Жду сервер, помощь не нужна", "файлы 7 и 8", "more");
    let body = (b.asked)().expect("продолжение");
    let text = last(&body);
    assert!(text.contains("уже ответил: «Жду сервер, помощь не нужна»") && text.contains("Осталось: файлы 7 и 8"), "{text}");
    let at = b.chat.messages.iter().position(|m| m.content.starts_with("Жду сервер")).unwrap();
    assert!(recap::replies(&b.chat.messages, at));
}

#[test]
fn the_same_reminder_is_written_once_and_is_not_progress() {
    let mut game = Game::open();
    let same = json!({"what":"проверить загрузку","when":"через 1 час","who":"user"});
    let mut said = Vec::new();
    for _ in 0..4 {
        game.b.call("schedule", same.clone());
        game.after();
        said.push(game.b.results().pop().unwrap().1);
    }
    assert_eq!(game.b.agent.agenda.plans().len(), 1);
    assert!(said[0].starts_with("Записано") && said[1].contains("уже есть"), "{said:?}");
    assert!(said[3].contains("тот же результат") && said[3].contains("wait"), "{said:?}");
}
