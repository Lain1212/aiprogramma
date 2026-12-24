use super::*;
use crate::{agent::rescue::REVIVED, runtime::trouble};

impl Bench {
    fn fall(&mut self) {
        self.out.send(Event::Fell);
        self.tick();
        assert!((self.asked)().is_none(), "упавшую модель спрашивать не о чем");
    }

    fn rise(&mut self) -> Value {
        self.out.send(Event::Ready(Ready { ctx: 16384, vision: true, gpu: true, spills: None, pace: None }));
        self.tick();
        let first = (self.asked)().expect("запрос после перезапуска");
        if first["max_tokens"] != 1 {
            return first;
        }
        self.out.send(Event::Done(Ok(Reply::default())));
        (self.asked)().expect("сам вопрос")
    }

    fn revivals(&self) -> usize {
        self.chat.messages.iter().filter(|m| m.notice.as_deref() == Some(REVIVED)).count()
    }
}

#[test]
fn a_fallen_engine_repeats_only_the_unfinished_answer() {
    let mut b = bench(Mode::Auto, |s| s.think = true);
    b.say("Создай файл и расскажи о нём");
    b.call("write_file", json!({"path":"a.txt","content":"1"}));
    let before = b.next_request();
    std::fs::write(b.dir.join("work/a.txt"), "правка пользователя").unwrap();
    b.out.send(Event::Delta(Delta::Thinking("Почти готово".into())));
    b.out.send(Event::Delta(Delta::Text("Файл соз".into())));
    b.fall();
    assert!(matches!(b.agent.state, State::Waiting));
    let after = b.rise();
    assert_eq!(after, before, "модель читает то же самое, без следов падения");
    b.out.send(Event::Delta(Delta::Thinking("Готово".into())));
    b.reply("Файл создан.");
    assert!(b.agent.idle());
    let last = b.chat.messages.last().unwrap();
    assert_eq!((last.content.as_str(), last.thinking.as_str()), ("Файл создан.", "Готово"));
    assert!(last.notice.is_none() && last.took > 0.);
    assert_eq!((b.revivals(), b.results().len(), b.chat.messages.len()), (1, 1, 5));
    let text = std::fs::read_to_string(b.dir.join("work/a.txt")).unwrap();
    assert_eq!(text, "правка пользователя", "сделанное не повторяется");
    assert!(!b.say("Ещё")["messages"].to_string().contains("перезапущена"));
}

#[test]
fn a_fall_during_an_action_does_not_lose_its_result() {
    let mut b = Bench::new(Mode::Auto);
    b.say("Создай файл");
    b.call("write_file", json!({"path":"a.txt","content":"1"}));
    assert!(matches!(b.agent.state, State::Working(_)));
    b.out.send(Event::Fell);
    let start = Instant::now();
    while !matches!(b.agent.state, State::Waiting) && start.elapsed().as_secs() < 10 {
        b.tick();
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(b.results()[0].0, Outcome::Ok);
    let body = b.rise();
    assert_eq!(body["messages"].as_array().unwrap().last().unwrap()["role"], "tool");
    b.reply("Готово");
    assert!(b.agent.idle() && b.revivals() == 1 && b.dir.join("work/a.txt").is_file());
}

#[test]
fn a_question_outlives_the_engine() {
    let mut b = Bench::new(Mode::Ask);
    b.say("Создай файл");
    b.call("write_file", json!({"path":"a.txt","content":"1"}));
    b.fall();
    assert!(matches!(b.agent.state, State::Asking(_)));
    b.with(|a, c, e| a.decide(c, e, Decision::Once));
    b.out.send(Event::Ready(Ready { ctx: 16384, vision: true, gpu: true, spills: None, pace: None }));
    let warm = b.next_request();
    assert_eq!(warm["max_tokens"], 1);
    b.out.send(Event::Done(Ok(Reply::default())));
    b.next_request();
    b.reply("Готово");
    assert!(b.agent.idle() && b.results()[0].0 == Outcome::Ok);
}

#[test]
fn a_fallen_engine_goes_on_with_the_helper() {
    let mut b = Bench::new(Mode::Ask);
    std::fs::write(b.dir.join("work/a.txt"), "чай 100").unwrap();
    b.say("Сравни");
    b.call("ask_helpers", json!({"tasks":["Первое","Второе"]}));
    (b.asked)().unwrap();
    b.call("read_file", json!({"path":"a.txt"}));
    let before = b.next_request();
    b.out.send(Event::Delta(Delta::Text("Чай сто".into())));
    b.fall();
    assert!(matches!(b.agent.state, State::Waiting));
    let stages: Vec<_> = b.agent.helpers().iter().map(|h| h.stage).collect();
    assert_eq!(stages, [Stage::Working, Stage::Waiting]);
    assert_eq!(b.rise(), before);
    b.reply("Чай стоит 100.");
    assert!((b.asked)().expect("второй помощник").to_string().contains("Второе"));
    b.reply("Готово.");
    let body = b.next_request();
    let body = if body["max_tokens"] == 1 {
        b.out.send(Event::Done(Ok(Reply::default())));
        (b.asked)().unwrap()
    } else {
        body
    };
    let report = body["messages"].as_array().unwrap().last().unwrap()["content"].to_string();
    assert!(report.contains("Чай стоит 100.") && report.contains("Готово."), "{report}");
    b.reply("Сравнил");
    assert!(b.agent.idle() && b.revivals() == 1);
}

#[test]
fn a_long_answer_goes_on_after_the_fall() {
    let mut b = Bench::new(Mode::Auto);
    b.say("Напиши рассказ");
    b.cut("Жили-были дед");
    (b.asked)().expect("продолжение");
    b.out.send(Event::Delta(Delta::Text(" и ба".into())));
    b.fall();
    let said = b.rise()["messages"].as_array().unwrap().last().unwrap().clone();
    assert_eq!((&said["role"], &said["content"]), (&json!("assistant"), &json!("Жили-были дед и ба")));
    b.reply("ба.");
    assert!(b.quiet() && b.revivals() == 1 && !b.chat.goal.open);
    assert_eq!(b.chat.messages.last().unwrap().content, "Жили-были дед и баба.");
}

#[test]
fn the_question_about_the_goal_is_asked_again() {
    let mut b = Bench::new(Mode::Auto);
    b.say("Создай шесть файлов");
    for i in 0..6 {
        b.call("write_file", json!({"path":format!("{i}.txt"),"content":"1"}));
        b.next_request();
    }
    b.reply("Готово");
    let before = (b.asked)().expect("вопрос о цели");
    assert_eq!(before["tool_choice"], "none");
    b.out.send(Event::Delta(Delta::Text("{\"left\":".into())));
    b.fall();
    assert_eq!(b.rise(), before);
    b.reply(&json!({"left":"","verdict":"done"}).to_string());
    assert!(b.quiet() && b.revivals() == 1 && !b.chat.goal.open);
    assert_eq!(b.chat.messages.last().unwrap().content, "Готово");
}

#[test]
fn a_correction_is_taken_while_the_engine_restarts() {
    let mut b = Bench::new(Mode::Auto);
    b.say("Расскажи о чае");
    b.out.send(Event::Delta(Delta::Text("Чай бывает".into())));
    b.tick();
    b.with(|a, c, e| a.add(c, e, "и о кофе", Vec::new()));
    b.fall();
    let (text, count) = asked_last(&b.rise());
    assert!(text.contains("о чае") && text.contains("и о кофе") && count == 2, "{text}");
    b.reply("Чай и кофе");
    assert!(b.agent.idle() && b.agent.addition.is_none());
}

#[test]
fn stopping_a_restarting_engine_is_final() {
    let mut b = Bench::new(Mode::Auto);
    b.say("Расскажи");
    b.fall();
    b.with(|a, c, _| a.stop(c, "Остановлено"));
    assert!(b.agent.idle());
    b.out.send(Event::Ready(Ready { ctx: 16384, vision: true, gpu: true, spills: None, pace: None }));
    b.tick();
    assert_eq!((b.asked)().expect("прогрев")["max_tokens"], 1);
    assert!((b.asked)().is_none() && b.revivals() == 0);
    assert_eq!(b.chat.messages.last().unwrap().notice.as_deref(), Some("Остановлено"));
}

#[test]
fn an_engine_that_gave_up_is_explained_but_the_action_is_kept() {
    let mut b = Bench::new(Mode::Auto);
    b.say("Создай файл");
    b.call("write_file", json!({"path":"a.txt","content":"1"}));
    b.out.send(Event::Exited("Модель падает раз за разом".into()));
    let start = Instant::now();
    while !b.agent.idle() && start.elapsed().as_secs() < 30 {
        b.tick();
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(b.results()[0].0, Outcome::Ok);
    assert!(b.agent.idle() && b.chat.messages.last().unwrap().notice.is_some());
}

fn until(b: &mut Bench, limit: u64, done: impl Fn(&Bench) -> bool) {
    let start = Instant::now();
    while !done(b) {
        b.tick();
        assert!(start.elapsed().as_secs() < limit, "{:?} {:?}", b.agent.state, b.agent.host.status);
        thread::sleep(Duration::from_millis(5));
    }
}

fn writes(b: &Bench) -> bool {
    matches!(b.agent.state, State::Thinking { .. })
        && b.chat.messages.last().is_some_and(|m| m.content.chars().count() > 20)
}

fn finish(b: &mut Bench, limit: u64) {
    let said = |b: &Bench| b.chat.messages.last().unwrap().content.clone();
    let (start, mut before, mut grown) = (Instant::now(), said(b), Instant::now());
    while !b.agent.idle() {
        b.tick();
        let now = said(b);
        if now != before {
            (before, grown) = (now, Instant::now());
        }
        assert!(grown.elapsed().as_secs() < 60, "замолчал на {:?}", crate::text::tail(&before, 300));
        if start.elapsed().as_secs() > limit {
            println!("пишет без конца, {} знаков: {:?}", before.chars().count(), crate::text::tail(&before, 600));
            b.with(|a, c, _| a.stop(c, "Остановлено"));
            b.chat.push(ChatMessage::new(Role::User, "Напиши одно слово: да."));
            b.with(|a, c, e| a.begin(c, e));
            return until(b, 60, |b| b.agent.idle());
        }
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
#[ignore = "Set TEST_SERVER, TEST_GGUF and TEST_MMPROJ"]
fn real_server_falls_and_the_task_goes_on() {
    let mut b = real(Mode::Auto);
    until(&mut b, 120, |b| b.agent.host.ready().is_some());
    let command = if cfg!(windows) { "Start-Sleep 3; Add-Content журнал.txt раз" } else { "sleep 3; echo раз >> журнал.txt" };
    b.chat.push(ChatMessage::new(Role::User, "Допиши в журнал.txt слово «раз»."));
    let mut asked = ChatMessage::new(Role::Assistant, "");
    asked.calls = vec![ToolCall {
        id: "1".into(),
        name: "run_command".into(),
        arguments: json!({"command":command}).to_string(),
    }];
    b.agent.turn = Turn { id: "t".into(), queue: asked.calls.clone().into(), started: Some(Instant::now()), ..Turn::default() };
    b.chat.push(asked);
    b.with(|a, c, e| a.next(c, e));
    let mut start = Instant::now();
    let mut lap = |what: &str| {
        println!("{what}: {:.1} с", start.elapsed().as_secs_f32());
        start = Instant::now();
    };
    trouble::kill();
    until(&mut b, 200, |b| b.agent.idle());
    lap("убит во время действия, но задачу закончил");
    b.chat.push(ChatMessage::new(Role::User, "Подробно, в десяти предложениях, расскажи о море."));
    b.with(|a, c, e| a.begin(c, e));
    until(&mut b, 200, writes);
    lap("снова пишет");
    trouble::kill();
    until(&mut b, 10, |b| matches!(b.agent.state, State::Waiting));
    until(&mut b, 200, |b| b.agent.idle() || writes(b));
    lap("убит посреди ответа и пишет дальше");
    finish(&mut b, 120);
    lap("договорил");
    let calls: Vec<_> = b.chat.messages.iter().flat_map(|m| &m.calls).collect();
    for call in &calls {
        println!("{} {}", call.name, crate::text::clip(&call.arguments, 120));
    }
    let told = b.chat.messages.iter().filter(|m| m.tool.as_ref().is_some_and(|t| t.call_id == "1")).count();
    assert_eq!((b.revivals(), told, b.results()[0].0), (2, 1, Outcome::Ok));
    let log = std::fs::read_to_string(b.dir.join("work/журнал.txt")).unwrap();
    let own = calls.iter().filter(|c| c.arguments.contains("журнал")).count();
    let times = log.trim_start_matches('\u{feff}').lines().filter(|line| line.trim() == "раз").count();
    assert!(times <= own && (times > 0 || own > 1), "сделано не один раз: {times} из {own}, {log:?}");
    trouble::freeze();
    lap("подвешен");
    b.chat.push(ChatMessage::new(Role::User, "Ответь одним словом: какого цвета трава?"));
    b.with(|a, c, e| a.begin(c, e));
    until(&mut b, 60, |b| matches!(b.agent.state, State::Waiting));
    lap("замечен");
    until(&mut b, 300, |b| b.agent.idle());
    lap("договорил");
    for m in b.chat.messages.iter().filter(|m| m.role == Role::Assistant && m.calls.is_empty()) {
        println!("{:?} {:?}", m.notice, crate::text::clip(&m.content, 300));
    }
    let last = b.chat.messages.last().unwrap();
    assert!(!last.content.is_empty() && last.notice.is_none() && b.revivals() == 3);
}
