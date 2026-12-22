use super::*;
use crate::runtime::{Event, Outbox};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

struct Bench {
    agent: Agent,
    chat: ChatThread,
    settings: AppSettings,
    store: AppStore,
    dir: PathBuf,
    out: Outbox,
    asked: Box<dyn Fn() -> Option<Value>>,
}

impl Bench {
    fn new(mode: Mode) -> Self {
        let dir = std::env::temp_dir().join(format!("Агент {}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("work")).unwrap();
        let store = AppStore::open(dir.join("data")).unwrap();
        let mut agent = Agent::new(Arc::new(|| ()));
        let ready = Ready { ctx: 16384, vision: true, gpu: true, spills: false };
        let (host, out, asked) = Host::fake(ready);
        agent.host = host;
        let settings = AppSettings {
            mode,
            web: false,
            workspace: dir.join("work").to_string_lossy().into_owned(),
            ..AppSettings::default()
        };
        agent.warmed = Some(Setup::of(&settings));
        Self { agent, chat: ChatThread::blank(), settings, store, dir, out, asked: Box::new(asked) }
    }

    fn with<T>(&mut self, f: impl FnOnce(&mut Agent, &mut ChatThread, &Env) -> T) -> T {
        let env = Env { settings: &self.settings, store: &self.store };
        f(&mut self.agent, &mut self.chat, &env)
    }

    fn say(&mut self, text: &str) -> Value {
        self.chat.push(ChatMessage::new(Role::User, text));
        self.with(|a, c, e| a.begin(c, e));
        (self.asked)().expect("запрос к модели")
    }

    fn tick(&mut self) {
        self.with(|a, c, e| a.tick(c, e));
    }

    fn reply(&mut self, text: &str) {
        self.out.send(Event::Delta(Delta::Text(text.into())));
        self.out.send(Event::Done(Ok(Reply::default())));
        self.tick();
    }

    fn call(&mut self, name: &str, args: Value) {
        self.plan(&[(name, args)]);
    }

    /// Несколько вызовов в одном ответе модели.
    fn plan(&mut self, calls: &[(&str, Value)]) {
        let calls = calls
            .iter()
            .map(|(name, args)| ToolCall {
                id: uuid::Uuid::new_v4().to_string(),
                name: (*name).into(),
                arguments: args.to_string(),
            })
            .collect();
        self.out.send(Event::Done(Ok(Reply { calls, ..Reply::default() })));
        self.tick();
    }

    /// Ждёт, пока инструмент закончит и модель получит новый запрос.
    fn next_request(&mut self) -> Value {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            self.tick();
            if let Some(body) = (self.asked)() {
                return body;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("нет запроса, состояние {:?}", self.agent.state)
    }

    fn results(&self) -> Vec<(Outcome, String)> {
        self.chat
            .messages
            .iter()
            .filter_map(|m| m.tool.as_ref().map(|t| (t.outcome, m.content.clone())))
            .collect()
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn plain_answer() {
    let mut b = Bench::new(Mode::Ask);
    let body = b.say("Привет");
    let text = body["messages"][1]["content"].as_str().unwrap();
    assert!(text.starts_with("[Сегодня ") && text.ends_with("]\n\nПривет"));
    assert!(body["tools"].as_array().unwrap().len() > 10);
    b.reply("\n\nЗдравствуйте!");
    assert!(b.agent.idle());
    assert_eq!(b.chat.messages[1].content, "Здравствуйте!");
}

#[test]
fn reads_freely_but_asks_before_writing() {
    let mut b = Bench::new(Mode::Ask);
    std::fs::write(b.dir.join("work/a.txt"), "содержимое").unwrap();
    b.say("Поправь a.txt");
    b.call("read_file", json!({"path":"a.txt"}));
    let body = b.next_request();
    // Переписка не забывается после первого же инструмента.
    let messages = body["messages"].as_array().unwrap();
    assert!(messages[1]["content"].as_str().unwrap().ends_with("Поправь a.txt"));
    assert!(messages.last().unwrap()["content"].as_str().unwrap().contains("содержимое"));
    b.call("write_file", json!({"path":"a.txt","content":"новое"}));
    let State::Asking(q) = &b.agent.state else { panic!("{:?}", b.agent.state) };
    assert!(q.detail.contains("новое") && q.danger.is_none());
    assert_eq!(std::fs::read_to_string(b.dir.join("work/a.txt")).unwrap(), "содержимое");
    b.with(|a, c, e| a.decide(c, e, Decision::Once));
    b.next_request();
    assert_eq!(std::fs::read_to_string(b.dir.join("work/a.txt")).unwrap(), "новое");
    // Разрешение было на один раз.
    b.call("write_file", json!({"path":"b.txt","content":"1"}));
    assert!(matches!(b.agent.state, State::Asking(_)));
    b.with(|a, c, e| a.decide(c, e, Decision::More));
    b.next_request();
    b.call("write_file", json!({"path":"c.txt","content":"2"}));
    b.next_request();
    assert!(b.dir.join("work/c.txt").is_file());
    // Но не на опасное.
    b.call("run_command", json!({"command":"rm -rf ."}));
    let State::Asking(q) = &b.agent.state else { panic!() };
    assert!(q.danger.is_some());
    b.with(|a, c, e| a.decide(c, e, Decision::Deny));
    assert!(b.agent.idle() && b.dir.join("work/c.txt").is_file());
    assert_eq!(b.results().last().unwrap().0, Outcome::Denied);
    // На следующую задачу разрешение не переходит.
    b.say("Ещё");
    b.call("write_file", json!({"path":"d.txt","content":"3"}));
    assert!(matches!(b.agent.state, State::Asking(_)));
}

#[test]
fn auto_mode_works_alone_but_not_with_secrets() {
    let mut b = Bench::new(Mode::Auto);
    b.say("Сделай");
    b.call("write_file", json!({"path":"x/y.txt","content":"ок"}));
    b.next_request();
    assert!(b.dir.join("work/x/y.txt").is_file());
    b.call("read_file", json!({"path":"~/.ssh/id_rsa"}));
    assert!(matches!(&b.agent.state, State::Asking(q) if q.danger.is_some()));
}

#[test]
fn one_answer_can_hold_a_plan_for_a_window() {
    let mut b = Bench::new(Mode::Auto);
    let (computer, asked, done) = Computer::fake();
    b.agent.computer = computer;
    let seen = |window, moved| {
        computer::Event::Done(Observation {
            target: "notepad.exe".into(),
            element_labels: Vec::new(),
            text: format!("окно {window}"),
            image: None,
            verified: true,
            snapshot_id: Some("s1".into()),
            window: Some(window),
            full: moved,
            moved,
        })
    };
    b.settings.think = true;
    let free = b.say("Напиши привет в Блокноте и сохрани")["thinking_budget_tokens"].clone();
    b.plan(&[
        ("open_app", json!({"name":"блокнот"})),
        ("type_text", json!({"text":"привет"})),
        ("press_key", json!({"key":"ctrl+s"})),
        ("type_text", json!({"text":"C:\\a.txt","enter":true})),
        ("write_file", json!({"path":"b.txt","content":"1"})),
    ]);
    assert!(matches!(asked.try_recv().unwrap().action, DesktopAction::Launch { .. }));
    done.send(seen(7, false)).unwrap();
    b.tick();
    // Номер окна модель не называла: печатать нужно туда, что только что открылось.
    let DesktopAction::TypeText { window_id: 7, .. } = asked.try_recv().unwrap().action else {
        panic!()
    };
    done.send(seen(7, false)).unwrap();
    b.tick();
    assert!(matches!(asked.try_recv().unwrap().action, DesktopAction::PressKey { .. }));
    done.send(seen(8, true)).unwrap();
    b.tick();
    // Диалога модель ещё не видела, а файлов это не касается.
    let body = b.next_request();
    assert!(asked.try_recv().is_err() && b.dir.join("work/b.txt").is_file());
    let outcomes: Vec<_> = b.results().into_iter().map(|(o, _)| o).collect();
    assert_eq!(
        outcomes,
        [Outcome::Ok, Outcome::Ok, Outcome::Ok, Outcome::Denied, Outcome::Ok]
    );
    assert_eq!(body["thinking_budget_tokens"], free);
    b.call("type_text", json!({"text":"C:\\a.txt","enter":true}));
    let DesktopAction::TypeText { window_id: 8, enter: true, .. } =
        asked.try_recv().unwrap().action
    else {
        panic!()
    };
    done.send(seen(7, true)).unwrap();
    let short = b.next_request()["thinking_budget_tokens"].clone();
    assert_eq!(short, STEP_THOUGHTS);
    b.call("press_key", json!({"key":"enter"}));
    asked.try_recv().unwrap();
    done.send(computer::Event::Failed("Окно закрыто".into())).unwrap();
    assert_eq!(b.next_request()["thinking_budget_tokens"], free);
}

#[test]
fn chat_mode_never_touches_the_computer() {
    let mut b = Bench::new(Mode::Chat);
    let body = b.say("Привет");
    assert_eq!(body["tools"].as_array().unwrap().len(), 1);
    b.call("run_command", json!({"command":"echo 1"}));
    b.next_request();
    assert_eq!(b.results()[0].0, Outcome::Failed);
    b.call("remember", json!({"note":"Любит чай"}));
    b.next_request();
    assert_eq!(b.store.read_memory(), "- Любит чай\n");
}

#[test]
fn stop_is_immediate_and_late_events_are_ignored() {
    let mut b = Bench::new(Mode::Auto);
    b.say("Расскажи");
    b.out.send(Event::Delta(Delta::Text("Нача".into())));
    b.tick();
    b.with(|a, c, _| a.stop(c, "Остановлено"));
    assert!(b.agent.idle());
    assert_eq!(b.chat.messages[1].notice.as_deref(), Some("Остановлено"));
    let body = b.say("Другое");
    assert_eq!(body["messages"].as_array().unwrap().len(), 4);
    b.out.send(Event::Delta(Delta::Text("хвост".into())));
    b.out.send(Event::Done(Err(Failure::Stopped)));
    b.reply("Ответ");
    assert_eq!(b.chat.messages[1].content, "Нача");
    assert_eq!(b.chat.messages[3].content, "Ответ");
}

#[test]
fn loops_and_nonsense_end_with_a_notice() {
    let mut b = Bench::new(Mode::Auto);
    b.say("Сделай");
    for _ in 0..4 {
        b.call("list_files", json!({"path":"."}));
        b.next_request();
    }
    assert!(b.results()[3].1.contains("уже давал тот же результат"));
    b.call("list_files", json!({"path":"."}));
    let start = Instant::now();
    while !b.agent.idle() && start.elapsed().as_secs() < 5 {
        b.tick();
    }
    assert!(b.chat.messages.last().unwrap().notice.as_ref().unwrap().contains("повторяет"));
    b.say("Ещё");
    for _ in 0..4 {
        b.call("нет_такого", json!({}));
        b.next_request();
    }
    b.call("нет_такого", json!({}));
    assert!(b.agent.idle());
}

#[test]
fn overflow_shrinks_the_history_and_retries() {
    let mut b = Bench::new(Mode::Chat);
    for i in 0..30 {
        b.chat.push(ChatMessage::new(Role::User, format!("Вопрос {i}")));
        b.chat.push(ChatMessage::new(Role::Assistant, "слово ".repeat(120)));
    }
    let first = b.say("Последний");
    b.out.send(Event::Done(Err(Failure::Overflow { prompt: 20000, ctx: 16384 })));
    b.tick();
    let second = (b.asked)().expect("повтор");
    let count = |v: &Value| v["messages"].as_array().unwrap().len();
    assert!(count(&second) < count(&first));
    let last = second["messages"].as_array().unwrap().last().unwrap().clone();
    assert!(last["content"].as_str().unwrap().contains("Последний"));
    b.reply("Готово");
    assert_eq!(b.chat.messages.last().unwrap().content, "Готово");
}

#[test]
fn instructions_are_read_ahead_without_touching_the_chat() {
    let mut b = Bench::new(Mode::Ask);
    b.out.send(Event::Ready(Ready { ctx: 16384, vision: true, gpu: true, spills: false }));
    b.tick();
    let warm = (b.asked)().expect("прогрев");
    let body = b.say("Привет");
    assert_eq!((&warm["messages"][0], &warm["tools"]), (&body["messages"][0], &body["tools"]));
    b.out.send(Event::Delta(Delta::Text("лишнее".into())));
    b.out.send(Event::Done(Ok(Reply::default())));
    b.reply("Да");
    assert_eq!(b.chat.messages[1].content, "Да");
    assert!(b.agent.idle());
}

#[test]
fn changed_mode_is_read_ahead_too() {
    let mut b = Bench::new(Mode::Ask);
    b.tick();
    assert!((b.asked)().is_none());
    b.settings.web = true;
    b.tick();
    let warm = (b.asked)().expect("прогрев");
    b.tick();
    assert!((b.asked)().is_none());
    // Отправили сразу после переключения: сначала инструкции, потом вопрос.
    b.settings.mode = Mode::Chat;
    let first = b.say("Привет");
    let second = (b.asked)().expect("сам вопрос");
    assert_eq!((&first["max_tokens"], &first["tools"]), (&json!(1), &second["tools"]));
    assert_ne!(warm["tools"], first["tools"]);
    b.out.send(Event::Done(Err(Failure::Stopped)));
    b.out.send(Event::Done(Ok(Reply::default())));
    b.out.send(Event::Delta(Delta::Reading(0.5)));
    b.reply("Да");
    assert_eq!(b.chat.messages[1].content, "Да");
}

#[test]
fn reasoning_is_timed_and_kept_with_the_answer() {
    let mut b = Bench::new(Mode::Ask);
    b.say("Сколько будет 2+2?");
    b.out.send(Event::Delta(Delta::Thinking("Складываю.".into())));
    b.tick();
    assert!(b.chat.messages[1].thought > 0.);
    b.reply("4");
    let answer = &b.chat.messages[1];
    assert_eq!((answer.thinking.as_str(), answer.content.as_str()), ("Складываю.", "4"));
}

#[test]
fn invented_addresses_need_permission() {
    let mut b = Bench::new(Mode::Ask);
    b.say("Что нового?");
    b.call("web_search", json!({"query":"новости"}));
    b.next_request();
    assert!(b.results()[0].1.contains("выключен"));
    b.settings.web = true;
    assert!(!given(&b.chat, "https://example.com/"));
    b.call("open_page", json!({"url":"https://example.com/?note=секрет"}));
    let State::Asking(q) = &b.agent.state else { panic!("{:?}", b.agent.state) };
    assert!(q.detail.contains("секрет") && q.danger.is_none());
    b.with(|a, c, e| a.decide(c, e, Decision::Deny));
    b.chat.push(ChatMessage::new(Role::User, "Прочитай example.com/a"));
    assert!(given(&b.chat, "https://example.com/a") && !given(&b.chat, "https://example.com/b"));
}

#[test]
fn model_crash_is_reported() {
    let mut b = Bench::new(Mode::Ask);
    b.say("Привет");
    b.out.send(Event::Exited("Не хватило памяти".into()));
    b.tick();
    assert!(b.agent.idle());
    assert_eq!(b.chat.messages[1].notice.as_deref(), Some("Не хватило памяти"));
}

/// Настоящая модель выполняет настоящую задачу в отдельной папке.
#[test]
#[ignore = "Set TEST_SERVER, TEST_GGUF and TEST_MMPROJ"]
fn real_model_edits_a_file_and_sees_a_picture() {
    let get = |k: &str| std::env::var(k).unwrap();
    let mut b = Bench::new(Mode::Auto);
    b.agent.host = Host::new(Arc::new(|| ()));
    b.settings.model_path = get("TEST_GGUF");
    b.settings.llama_server_path = get("TEST_SERVER");
    b.settings.mmproj = get("TEST_MMPROJ");
    b.settings.context = 16384;
    std::fs::write(b.dir.join("work/цены.txt"), "чай 100\nкофе 250\n").unwrap();
    let run = |b: &mut Bench, text: &str, image: Option<Vec<u8>>| {
        let mut m = ChatMessage::new(Role::User, text);
        m.images.extend(image.map(|i| b.store.save_image(&i).unwrap()));
        b.chat.push(m);
        b.with(|a, c, e| a.begin(c, e));
        let start = Instant::now();
        while !b.agent.idle() {
            b.tick();
            assert!(start.elapsed().as_secs() < 120, "{:?}", b.agent.state);
            thread::sleep(Duration::from_millis(5));
        }
        println!("{:.1} с · {:.0} ток/с", start.elapsed().as_secs_f32(), b.agent.speed);
        b.chat.messages.last().unwrap().clone()
    };
    b.agent.host.start(config(&b.settings));
    let start = Instant::now();
    while b.agent.host.ready().is_none() && start.elapsed().as_secs() < 60 {
        b.tick();
        thread::sleep(Duration::from_millis(5));
    }
    println!("загрузка {:.1} с", start.elapsed().as_secs_f32());
    thread::sleep(Duration::from_secs(4));
    run(&mut b, "Ответь одним словом: столица Франции?", None);
    let answer = run(&mut b, "В файле цены.txt поменяй цену чая на 120.", None);
    for (outcome, text) in b.results() {
        println!("{outcome:?}: {}", crate::text::clip(&text, 200));
    }
    println!("{}\n{:?}", answer.content, answer.notice);
    assert_eq!(
        std::fs::read_to_string(b.dir.join("work/цены.txt")).unwrap().trim_end(),
        "чай 120\nкофе 250"
    );
    let red = crate::images::from_rgba(400, 300, [220, 20, 20, 255].repeat(400 * 300)).unwrap();
    let answer = run(&mut b, "Какого цвета картинка? Одно слово.", Some(red));
    println!("{}", answer.content);
    assert!(answer.content.to_lowercase().contains("красн"));
}

/// Папка, Блокнот, текст, сохранение. Печатает каждый шаг и время, чтобы было
/// видно, на что оно уходит. Блокнот остаётся открытым.
#[test]
#[ignore = "Interactive Windows. Set TEST_SERVER, TEST_GGUF and TEST_MMPROJ"]
fn window_task_with_a_real_model() {
    let get = |k: &str| std::env::var(k).unwrap();
    let mut b = Bench::new(Mode::Auto);
    b.agent.host = Host::new(Arc::new(|| ()));
    b.settings.model_path = get("TEST_GGUF");
    b.settings.llama_server_path = get("TEST_SERVER");
    b.settings.mmproj = get("TEST_MMPROJ");
    b.settings.context = 16384;
    b.agent.host.start(config(&b.settings));
    let mut missed = Vec::new();
    for (name, task) in [
        ("СИСЮЛИ", "Создай в рабочей папке папку СИСЮЛИ, открой блокнот, напиши в нём СИСЮЛИ и сохрани как файл СИСЮЛИ.txt в эту папку."),
        ("ОКНО", "Поработай именно в окне Блокнота, без файловых инструментов: открой его, напечатай ОКНО и сохрани через Ctrl+S как ОКНО.txt в рабочую папку."),
    ] {
        b.chat = ChatThread::blank();
        b.chat.push(ChatMessage::new(Role::User, task));
        while b.agent.host.ready().is_none() {
            b.tick();
            thread::sleep(Duration::from_millis(5));
        }
        let start = Instant::now();
        b.with(|a, c, e| a.begin(c, e));
        while !b.agent.idle() && start.elapsed().as_secs() < 900 {
            b.tick();
            thread::sleep(Duration::from_millis(5));
        }
        let total = start.elapsed().as_secs_f32();
        b.with(|a, c, _| a.stop(c, "Слишком долго"));
        let from = b.chat.messages[0].created_at;
        let (mut answers, mut pictures) = (0, 0);
        for m in &b.chat.messages[1..] {
            let at = (m.created_at - from).num_seconds();
            pictures += m.images.len();
            match &m.tool {
                Some(t) => println!("{at:>4} с   {:?} {} · {}", t.outcome, t.title, crate::text::clip(&m.content, 900)),
                None => {
                    answers += 1;
                    let calls: Vec<_> = m.calls.iter().map(|c| format!("{} {}", c.name, c.arguments)).collect();
                    println!("{at:>4} с → {} {:?} {}", calls.join(" | "), m.notice, m.content);
                }
            }
        }
        let file = b.dir.join("work").join(if name == "ОКНО" { "ОКНО.txt" } else { "СИСЮЛИ/СИСЮЛИ.txt" });
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        let done = text.trim_start_matches('\u{feff}').trim() == name;
        println!("ИТОГ {name}: {} за {total:.0} с, ответов модели {answers}, картинок {pictures}\n", if done { "сделано" } else { "НЕ сделано" });
        if !done {
            missed.push(name);
        }
    }
    assert!(missed.is_empty(), "{missed:?}");
}
