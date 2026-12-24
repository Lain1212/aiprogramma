use super::*;
use crate::{
    chat::Finish,
    storage::{Aside, ToolResult, Will, Window},
};

impl Bench {
    fn step(&mut self, name: &str, args: Value) -> Value {
        self.call(name, args);
        loop {
            let body = self.next_request();
            if !asks(&body, "notes") {
                return body;
            }
            self.reply(&json!({"notes":["Код от архива 7431"]}).to_string());
        }
    }

    fn write(&mut self, name: usize) -> Value {
        self.step("write_file", json!({"path":format!("{name}.txt"),"content":"1"}))
    }

    pub(super) fn verdict(&mut self, said: &str, left: &str, verdict: &str) {
        self.reply(said);
        let body = (self.asked)().expect("вопрос о цели");
        assert!(asks(&body, "verdict") && last(&body).contains(said), "{}", last(&body));
        assert_eq!(body["tool_choice"], "none");
        self.reply(&json!({"left":left,"verdict":verdict}).to_string());
    }

    pub(super) fn cut(&mut self, text: &str) {
        self.out.send(Event::Delta(Delta::Text(text.into())));
        self.out.send(Event::Done(Ok(Reply { finish: Finish::Length, ..Reply::default() })));
        self.tick();
    }

    pub(super) fn quiet(&mut self) -> bool {
        self.agent.idle() && (self.asked)().is_none()
    }

    fn notice(&self) -> &str {
        self.chat.messages.last().unwrap().notice.as_deref().unwrap_or_default()
    }
}

pub(super) fn asks(body: &Value, field: &str) -> bool {
    body["response_format"]["json_schema"]["schema"]["properties"].get(field).is_some()
}

pub(super) fn last(body: &Value) -> String {
    body["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap().to_owned()
}

#[test]
fn hundreds_of_steps_reach_the_end() {
    let mut b = Bench::new(Mode::Auto);
    b.say("Создай триста файлов");
    let mut body = Value::Null;
    for i in 0..300 {
        body = b.write(i);
        let size = context::measure(&body["messages"]) + context::measure(&body["tools"]);
        assert!(size < 27_100, "шаг {i}: {size}");
    }
    let memos = b.chat.messages.iter().filter(|m| m.aside == Some(Aside::Notes)).count();
    assert!((1..40).contains(&memos), "выписок {memos}");
    let start = body["messages"][1]["content"].as_str().unwrap();
    for part in ["Создай триста файлов", "7431", "ещё действий до этого"] {
        assert!(start.contains(part), "{part}: {start}");
    }
    b.verdict("Готово", "", "done");
    assert!(b.quiet() && b.notice().is_empty() && !b.chat.goal.open);
    assert_eq!(b.chat.messages.last().unwrap().content, "Готово");
    assert_eq!(std::fs::read_dir(b.dir.join("work")).unwrap().count(), 300);
}

#[test]
fn the_question_about_the_goal_keeps_the_same_tools() {
    let mut b = Bench::new(Mode::Auto);
    b.say(LONG);
    let mut offer = crate::mcp::Offer::default();
    let tool = json!({"name":"echo","description":"Повторяет","inputSchema":{"type":"object"}});
    offer.add("unity", &crate::mcp::fixture::known(&[tool]), &Default::default());
    b.agent.offer = Arc::new(offer);
    b.settle();
    let mut body = Value::Null;
    for i in 0..6 {
        body = b.write(i);
    }
    assert!(body["tools"].to_string().contains("unity__echo"));
    b.reply("Готово");
    let question = (b.asked)().expect("вопрос о цели");
    assert!(asks(&question, "verdict") && !asks(&question, "leads"), "прочитанного не было");
    assert!(last(&question).contains("сколько плохих."), "просьба нужна целиком: {}", last(&question));
    assert_eq!(question["tools"], body["tools"]);
}

#[test]
fn the_question_about_the_goal_shows_the_last_thing_read() {
    let mut b = Bench::new(Mode::Auto);
    let work = b.dir.join("work");
    std::fs::create_dir_all(work.join("reviews")).unwrap();
    std::fs::write(work.join("reviews/1.txt"), "Хвалят.\nСледующий отзыв: 7.txt").unwrap();
    b.say(LONG);
    b.step("read_file", json!({"path":"reviews/1.txt"}));
    for i in 0..6 {
        b.write(i);
    }
    b.step("read_file", json!({"path":"5.txt"}));
    b.reply("Готово");
    let question = (b.asked)().expect("вопрос о цели");
    assert!(last(&question).contains("Следующий отзыв: 7.txt"), "своё не в счёт: {}", last(&question));
    let fields = question["response_format"]["json_schema"]["schema"]["properties"].to_string();
    let order = ["leads", "opened", "needed", "left", "verdict"].map(|name| fields.find(&format!("\"{name}\"")).unwrap());
    assert!(order.is_sorted(), "сначала цитата, потом решение: {fields}");
}

#[test]
fn the_user_decides_whether_to_check() {
    for will in [Will::Full, Will::Off] {
        let mut b = Bench::new(Mode::Auto);
        b.say("Создай файлы");
        b.chat.goal.will = will;
        let files = if will == Will::Full { 1 } else { 8 };
        for i in 0..files {
            b.write(i);
        }
        b.reply("Готово");
        assert_eq!(b.quiet(), will == Will::Off);
    }
}

#[test]
fn a_check_the_user_has_dropped_changes_nothing() {
    let mut b = Bench::new(Mode::Auto);
    b.say("Создай файлы");
    for i in 0..6 {
        b.write(i);
    }
    b.reply("Готово");
    assert!(asks(&(b.asked)().unwrap(), "verdict"));
    b.chat.goal.will = Will::Off;
    b.reply(&json!({"left":"ещё файл","verdict":"more"}).to_string());
    assert!(b.quiet() && b.notice().is_empty() && !b.chat.goal.open);
}

#[test]
fn a_short_task_gets_no_extra_questions() {
    let mut b = Bench::new(Mode::Auto);
    b.say("Создай файл");
    b.write(1);
    b.write(2);
    b.reply("Готово");
    assert!(b.quiet() && b.notice().is_empty() && !b.chat.goal.open);
}

#[test]
fn a_program_opened_at_the_end_leaves_work_ahead() {
    let mut b = Bench::new(Mode::Auto);
    let open = |b: &mut Bench| {
        let (computer, asked, done) = Computer::fake();
        b.agent.computer = computer;
        b.call("open_app", json!({"name":"блокнот"}));
        asked.try_recv().unwrap();
        done.send(computer::Event::Done(screen("Блокнот открыт"))).unwrap();
        b.next_request();
    };
    b.say("Создай папку, открой блокнот и напиши привет");
    b.write(1);
    open(&mut b);
    b.verdict("Блокнот открыт, введи текст", "написать привет", "more");
    let body = (b.asked)().expect("работа идёт дальше");
    assert!(last(&body).contains("написать привет"), "{}", last(&body));
    b.write(2);
    b.reply("Готово");
    assert!(b.quiet());

    b.say("Открой блокнот");
    open(&mut b);
    b.reply("Открыл");
    assert!(b.quiet(), "просили только открыть");
}

fn files(names: std::ops::Range<usize>) -> Vec<(&'static str, Value)> {
    names.map(|i| ("write_file", json!({"path":format!("{i}.txt"),"content":"1"}))).collect()
}

fn portions(body: &Value) -> Vec<usize> {
    let messages = body["messages"].as_array().unwrap();
    let counts = messages.iter().filter_map(|m| m["tool_calls"].as_array()).map(Vec::len);
    let counts: Vec<_> = counts.collect();
    let told: Vec<_> = messages.iter().filter(|m| m["role"] == "tool").collect();
    assert_eq!(told.len(), counts.iter().sum::<usize>());
    assert!(told.iter().all(|m| !m.to_string().contains("Не выполн")));
    counts
}

#[test]
fn every_call_of_a_long_answer_is_done() {
    let mut b = Bench::new(Mode::Auto);
    b.agent.gauge.ratio = 6.;
    b.say("Создай сорок файлов");
    b.out.send(Event::Delta(Delta::Text("Создаю".into())));
    b.plan(&files(0..40));
    let body = b.next_request();
    assert_eq!(portions(&body), [16, 16, 8]);
    assert_eq!(std::fs::read_dir(b.dir.join("work")).unwrap().count(), 40);
    b.verdict("Готово", "", "done");
    assert!(b.quiet() && b.notice().is_empty());
}

#[test]
fn whole_calls_of_a_cut_answer_are_done() {
    let mut b = Bench::new(Mode::Auto);
    b.say("Создай файлы");
    let calls = files(0..2).into_iter().map(|(name, args)| ToolCall {
        id: args["path"].to_string(),
        name: name.into(),
        arguments: args.to_string(),
    });
    let reply = Reply { calls: calls.collect(), finish: Finish::Length, ..Reply::default() };
    b.out.send(Event::Delta(Delta::Tool("write_file".into())));
    b.out.send(Event::Done(Ok(reply)));
    let body = b.next_request();
    assert!(last(&body).contains("write_file не поместился"), "{}", last(&body));
    assert_eq!(std::fs::read_dir(b.dir.join("work")).unwrap().count(), 2);
    assert!(!last(&b.write(2)).contains("не поместился"));
}

#[test]
fn the_rest_of_a_long_answer_is_dropped_with_its_way() {
    let mut b = Bench::new(Mode::Auto);
    b.say("Создай файлы");
    let mut calls = vec![("write_file", json!({})); 4];
    calls.extend(files(0..30));
    b.plan(&calls);
    assert!(last(&b.next_request()).contains("не ведёт к цели"));
    b.write(50);
    let made: Vec<_> = std::fs::read_dir(b.dir.join("work")).unwrap().flatten().collect();
    assert_eq!(made.iter().map(|f| f.file_name()).collect::<Vec<_>>(), ["50.txt"]);
}

#[test]
fn a_repeated_step_leads_to_another_way() {
    let mut b = Bench::new(Mode::Auto);
    b.say("Найди отчёт");
    for _ in 0..4 {
        b.step("list_files", json!({"path":"."}));
    }
    assert!(b.results()[3].1.contains("уже давал тот же результат"));
    let body = b.step("list_files", json!({"path":"."}));
    assert!(last(&body).contains("Этот способ не ведёт к цели") && last(&body).contains("«Найди отчёт»"));
    assert_eq!(body["tool_choice"], Value::Null);
    assert_eq!(body["messages"].as_array().unwrap().len(), 4);
    let told = |m: &ChatMessage| m.notice.as_ref().is_some_and(|n| n.contains("другой способ"));
    assert!(b.chat.messages.iter().any(told));
    assert!(!last(&b.write(1)).contains("не ведёт"));
    b.verdict("Нашёл", "", "done");
    assert!(b.quiet() && b.notice().is_empty());
}

#[test]
fn a_command_repeated_after_every_change_is_honest_work() {
    let mut b = Bench::new(Mode::Auto);
    std::fs::write(b.dir.join("work/a.txt"), "0").unwrap();
    b.say("Почини");
    for i in 0..12 {
        b.step("write_file", json!({"path":"b.txt","content":i.to_string()}));
        b.step("read_file", json!({"path":"a.txt"}));
    }
    assert!(b.chat.messages.iter().all(|m| m.aside.is_none() && m.hint.is_empty()));
}

#[test]
fn three_empty_turns_end_honestly() {
    let mut b = Bench::new(Mode::Auto);
    b.say("Прочитай");
    let mut body = Value::Null;
    let mut lines = 0;
    for tries in [5, 3, 3, 3] {
        for i in 1..=tries {
            assert_eq!(body["tool_choice"], Value::Null, "попытка {lines}");
            lines += 1;
            body = b.step("read_file", json!({"path":"нет.txt","lines":lines}));
            assert_eq!(last(&body).contains("Задача пользователя: «Прочитай»"), i == tries, "{lines}");
        }
    }
    assert_eq!(body["tool_choice"], "none");
    assert!(last(&body).contains("что нужно от него") && last(&body).contains("- Читаю нет.txt"));
    b.reply("Файла нет. Где он лежит?");
    assert!(b.quiet() && b.notice().is_empty() && !b.chat.goal.open);

    b.say("Ещё");
    for i in 0..9 {
        b.step("read_file", json!({"path":"нет.txt","lines":i + 1}));
        let new: String = (0..20).map(|w| format!("слово{i}x{w} ")).collect();
        std::fs::write(b.dir.join("work/есть.txt"), new).unwrap();
        b.step("read_file", json!({"path":"есть.txt","lines":i + 1}));
    }
    assert!(!b.agent.idle() && b.chat.messages.iter().rev().take(36).all(|m| m.aside.is_none()));
}

#[test]
fn wrong_calls_and_silence_end_honestly_too() {
    let mut b = Bench::new(Mode::Auto);
    b.say("Сделай");
    let mut body = Value::Null;
    for _ in 0..4 + 3 * 3 {
        assert_eq!(body["tool_choice"], Value::Null);
        body = b.step("нет_такого", json!({}));
    }
    assert_eq!(body["tool_choice"], "none");
    b.reply("");
    assert!(b.quiet() && b.notice().contains("рабочий способ"));

    b.say("Ещё");
    body = b.write(1);
    for _ in 0..4 {
        assert_eq!(body["tool_choice"], Value::Null);
        b.reply("");
        (b.asked)().expect("ещё одна попытка");
        b.reply("");
        body = (b.asked)().expect("другой способ");
    }
    assert_eq!(body["tool_choice"], "none");
    b.reply("Не вышло");
    assert!(b.quiet());
}

#[test]
fn a_closed_door_is_not_stormed() {
    let mut b = Bench::new(Mode::Auto);
    let keys = crate::paths::data().join("servers.json");
    b.say("Подключись к серверу");
    let body = b.step("read_file", json!({"path":keys}));
    assert!(last(&body).contains("служебная папка") && body["tool_choice"].is_null());
    let body = b.step("run_command", json!({"command":format!("cmd /c type \"{}\"", keys.display())}));
    assert!(last(&body).contains("служебная папка") && body["tool_choice"].is_null());
    b.write(1);
    let body = b.step("run_command", json!({"command":format!("python -c \"print(open(r'{}').read())\"", keys.display())}));
    assert_eq!(body["tool_choice"], "none");
    let text = last(&body);
    assert!(text.contains("Обходить запрет не нужно") && text.contains("что нужно от него"), "{text}");
    assert!(!text.contains("сделай иначе"), "{text}");
    b.reply("Ключ хранится в настройках приложения, туда мне нельзя.");
    assert!(b.quiet() && b.chat.goal.missed);
}

#[test]
fn a_refused_danger_ends_the_task() {
    let mut b = Bench::new(Mode::Auto);
    let old = b.dir.join("work/Старое");
    std::fs::create_dir_all(&old).unwrap();
    b.say("Освободи место");
    b.write(1);
    b.call("run_command", json!({"command":"Remove-Item Старое -Recurse -Force"}));
    assert!(b.question().danger.is_some());
    b.with(|a, c, e| a.decide(c, e, Decision::Deny));
    assert!(b.quiet() && old.is_dir() && !b.chat.goal.open);
    assert_eq!(b.results().last().unwrap().0, Outcome::Denied);
}

#[test]
fn going_in_circles_is_noticed_and_explained() {
    let mut b = Bench::new(Mode::Auto);
    let list = "носки перчатки бритва шампунь салфетки кружка полотенце";
    std::fs::write(b.dir.join("work/страница.txt"), list).unwrap();
    b.say("Собери корзину");
    let mut body = Value::Null;
    for i in 1..=16 {
        assert_eq!(body["tool_choice"], Value::Null, "шаг {i}");
        body = b.step("read_file", json!({"path":"страница.txt","lines":i}));
        let warned = [4, 7, 10, 13, 16].contains(&i);
        assert_eq!(last(&body).contains("Задача пользователя: «Собери корзину»"), warned, "шаг {i}");
        assert_eq!(body["chat_template_kwargs"]["enable_thinking"], warned && i < 16, "шаг {i}");
    }
    assert_eq!(body["tool_choice"], "none");
    b.reply("Не вышло: на странице одно и то же. Открыть магазин в вашем браузере?");
    assert!(b.quiet() && b.notice().is_empty());
    assert_eq!(b.say("Открой")["tool_choice"], Value::Null);
}

#[test]
fn work_reported_too_early_goes_on() {
    let mut b = Bench::new(Mode::Auto);
    b.say("Создай восемь файлов");
    for i in 0..6 {
        b.write(i);
    }
    b.verdict("Сделал шесть", "файлы 7 и 8", "more");
    let body = (b.asked)().expect("продолжение");
    assert!(last(&body).contains("Осталось: файлы 7 и 8") && body.get("response_format").is_none());
    assert!(!body["messages"].to_string().contains("Сделал шесть"));
    let early = b.chat.messages.iter().find(|m| m.aside == Some(Aside::Early)).unwrap();
    assert!(early.content == "Сделал шесть" && early.notice.as_ref().unwrap().contains("файлы 7 и 8"));
    b.write(6);
    b.write(7);
    b.verdict("Все восемь готовы", "", "done");
    assert!(b.quiet() && b.notice().is_empty());

    b.say("Ещё десять");
    for i in 10..16 {
        b.write(i);
    }
    b.verdict("Готово", "четыре файла", "more");
    (b.asked)().expect("продолжение");
    b.verdict("Готово", "четыре файла", "more");
    assert!(b.quiet() && b.notice() == "Осталось: четыре файла");
}

#[test]
fn a_plan_is_written_down_and_checked() {
    let mut b = Bench::new(Mode::Auto);
    b.say("Разбери почту");
    let body = b.step("plan", json!({"done":[],"left":["найти письма","ответить"]}));
    assert_eq!(last(&body), "Записано.");
    let plan = recap::plan(&b.chat.messages).unwrap();
    assert_eq!((plan.left.len(), recap::acts(&b.chat.messages)), (2, 0));
    b.write(1);
    b.verdict("Нашёл письма", "ответить", "more");
    (b.asked)().expect("продолжение");
    b.write(2);
    b.step("plan", json!({"done":["найти письма","ответить"],"left":[]}));
    b.reply("Готово");
    assert!(b.quiet(), "план выполнен, спрашивать не о чем");

    b.say("Ещё");
    let told: Vec<_> = (0..10)
        .map(|i| last(&b.step("plan", json!({"left":[format!("пункт {i}")]}))))
        .map(|text| text.contains("не ведёт к цели") && text.contains("пункт 9"))
        .collect();
    assert_eq!(told.iter().position(|told| *told), Some(9));
}

#[test]
fn stop_is_final_in_the_middle_of_anything() {
    let mut b = Bench::new(Mode::Auto);
    b.say("Создай файлы");
    for i in 0..6 {
        b.write(i);
    }
    b.reply("Готово");
    assert!(asks(&(b.asked)().unwrap(), "verdict") && b.agent.musing().is_some());
    b.with(|a, c, _| a.stop(c, "Остановлено"));
    b.out.send(Event::Done(Err(Failure::Stopped)));
    b.tick();
    assert!(b.quiet() && b.notice() == "Остановлено" && b.chat.goal.open);
    assert_eq!(b.chat.messages.last().unwrap().content, "Готово");
    b.say("Дальше");
    b.call("write_file", json!({"path":"x.txt","content":"1"}));
    b.with(|a, c, _| a.stop(c, "Остановлено"));
    thread::sleep(Duration::from_millis(50));
    b.tick();
    assert!(b.quiet() && b.agent.stopped);
}

#[test]
fn a_long_answer_is_written_to_the_end() {
    let mut b = Bench::new(Mode::Auto);
    b.say("Напиши рассказ");
    b.cut("Жили-были дед ");
    let body = (b.asked)().expect("продолжение");
    let said = body["messages"].as_array().unwrap().last().unwrap().clone();
    assert_eq!((&said["role"], &said["content"]), (&json!("assistant"), &json!("Жили-были дед")));
    assert_eq!(body["chat_template_kwargs"]["enable_thinking"], false);
    b.reply(" и баба.");
    assert!(b.quiet() && b.notice().is_empty());
    let texts: Vec<_> = b.chat.messages.iter().map(|m| m.content.as_str()).collect();
    assert_eq!(texts, ["Напиши рассказ", "Жили-были дед и баба."]);

    b.say("Ещё");
    b.cut(&"и снова одно и то же ".repeat(300));
    assert!(b.quiet() && b.notice().contains("слишком длинным") && !b.chat.goal.open);

    b.say("И ещё");
    let mut parts = 0;
    while !b.agent.idle() {
        b.cut(&(0..40).map(|i| format!("слово{parts}x{i} ")).collect::<String>());
        (b.asked)();
        parts += 1;
    }
    assert!((3..10).contains(&parts) && b.notice().contains("слишком длинным"));

    b.say("Запиши всё в файл");
    b.out.send(Event::Delta(Delta::Tool("write_file".into())));
    b.cut("");
    assert!(last(&(b.asked)().unwrap()).contains("Вызов write_file оборвался"));
}

#[test]
fn interrupted_work_goes_on_from_the_same_place() {
    let mut b = Bench::new(Mode::Auto);
    b.say("Создай файлы");
    b.write(1);
    b.plan(&[
        ("write_file", json!({"path":"2.txt","content":"1"})),
        ("write_file", json!({"path":"3.txt","content":"1"})),
    ]);
    let mut chat = b.chat.clone();
    b.with(|a, c, _| a.stop(c, "Остановлено"));
    chat.push(ChatMessage::new(Role::Assistant, ""));
    assert!(chat.goal.open);
    b.chat = chat;
    b.with(|a, c, e| a.begin(c, e));
    let body = (b.asked)().unwrap();
    assert_eq!(body["messages"].as_array().unwrap().len(), 7);
    assert!(last(&body).contains("Неизвестно, выполнилось ли это") && last(&body).contains("Работа прерывалась"));
    b.out.send(Event::Delta(Delta::Text("Готово, фай".into())));
    b.tick();
    b.with(|a, c, _| a.stop(c, "Остановлено"));
    b.out.send(Event::Done(Err(Failure::Stopped)));
    b.tick();
    b.with(|a, c, e| a.begin(c, e));
    assert_eq!(last(&(b.asked)().unwrap()), "Готово, фай");
    b.reply("лы на месте");
    assert!(b.quiet() && b.notice().is_empty() && !b.chat.goal.open);
    assert_eq!(b.chat.messages.last().unwrap().content, "Готово, файлы на месте");
}

#[test]
fn a_task_given_up_can_be_gone_on_with() {
    let mut b = Bench::new(Mode::Auto);
    b.say("Прочитай");
    for i in 0..5 + 3 * 3 {
        b.step("read_file", json!({"path":"нет.txt","lines":i + 1}));
    }
    b.reply("Файла нет. Где он лежит?");
    assert!(b.quiet() && b.chat.goal.missed && !b.chat.goal.open);
    b.with(|a, c, e| a.begin(c, e));
    let body = (b.asked)().expect("продолжение");
    let said = last(&body);
    assert!(said.contains("Файла нет. Где он лежит?") && said.contains("продолжать ту же задачу"), "{said}");
    assert!(body["tool_choice"].is_null() && !said.contains("Инструменты отключены"), "{said}");
    assert!(b.chat.goal.open && !b.chat.goal.missed);
}

#[test]
fn words_go_on_with_an_unfinished_task_or_start_another() {
    for same in [true, false] {
        let mut b = Bench::new(Mode::Auto);
        b.say("Собери отчёт");
        b.step("plan", json!({"done":[],"left":["посчитать","записать"]}));
        b.write(1);
        b.with(|a, c, _| a.stop(c, "Остановлено"));
        b.out.send(Event::Done(Err(Failure::Stopped)));
        b.tick();
        let mut message = ChatMessage::new(Role::User, "давай дальше");
        message.amid = true;
        b.chat.push(message);
        b.with(|a, c, e| a.begin(c, e));
        let question = (b.asked)().expect("вопрос о сообщении");
        assert!(asks(&question, "same") && last(&question).contains("«Собери отчёт»"), "{}", last(&question));
        assert!(last(&question).contains("«давай дальше»"));
        b.reply(&json!({"wants":"продолжить","same":same}).to_string());
        let body = (b.asked)().expect("работа");
        assert!(!asks(&body, "same") && last(&body).contains("давай дальше"));
        let said = b.chat.messages.iter().rfind(|m| m.role == Role::User).unwrap();
        assert!(said.added == same && !said.amid && said.content == "давай дальше");
        assert_eq!(context::goal(&b.chat.messages).contains("Собери отчёт"), same);
        assert_eq!(recap::plan(&b.chat.messages).is_some(), same);
        assert!(b.chat.goal.open);
    }
}

#[test]
fn work_done_by_commands_is_not_a_circle() {
    for changed in [true, false] {
        let mut b = Bench::new(Mode::Auto);
        b.say("Напиши программу");
        for i in 0..80 {
            b.with(|a, c, e| {
                c.messages.pop();
                a.pose(c, "run_command", json!({"command":format!("шаг {i}")}).to_string());
                a.state = State::Working("Команда".into());
                a.completed(c, e, Output { changed, ..Output::text("Готово, код 0\n(вывода нет)".into()) });
            });
            let mut body = (b.asked)().expect("следующий шаг");
            while asks(&body, "notes") {
                b.reply(&json!({"notes":["Код от архива 7431"]}).to_string());
                body = (b.asked)().expect("следующий шаг");
            }
            assert!(body["tool_choice"].is_null(), "шаг {i}");
        }
        let astray = b.chat.messages.iter().filter(|m| m.aside == Some(Aside::Failed)).count();
        assert_eq!(astray == 0, changed, "свёрнуто шагов: {astray}");
    }
}

pub(super) fn acted(chat: &mut ChatThread, name: &str, args: Value, title: &str, said: &str) {
    let id = uuid::Uuid::new_v4().to_string();
    let mut asked = ChatMessage::new(Role::Assistant, "");
    asked.calls.push(ToolCall { id: id.clone(), name: name.into(), arguments: args.to_string() });
    let mut done = ChatMessage::new(Role::Tool, said);
    done.tool = Some(ToolResult { call_id: id, title: title.into(), outcome: Outcome::Ok, observation: false });
    chat.messages.extend([asked, done]);
}

#[test]
fn a_huge_chat_fits_quickly_and_keeps_what_matters() {
    let mut chat = ChatThread::blank();
    chat.push(ChatMessage::new(Role::User, "Перебери весь архив"));
    for i in 0..1000 {
        let said = format!("Готово, код 0\n{}", "вывод ".repeat(40));
        acted(&mut chat, "run_command", json!({"command":format!("шаг {i}")}), &format!("Шаг {i}"), &said);
    }
    chat.messages[1002].tool.as_mut().unwrap().outcome = Outcome::Failed;
    let mut added = ChatMessage::new(Role::User, "и подпиши папки");
    added.added = true;
    chat.messages.insert(401, added);
    let limit = 12_000;
    let mut window = Window::default();
    let start = Instant::now();
    window.fit(&chat, limit);
    let took = start.elapsed();
    assert!(window.size(&chat, limit) <= limit && took < Duration::from_secs(3), "{took:?}");
    let text = json!(window.render(&chat, context::longest(limit), &mut |_| None)).to_string();
    for part in ["Перебери весь архив", "и подпиши папки", "Шаг 500 — Готово", "ещё действий до этого"] {
        assert!(text.contains(part), "{part}: {text}");
    }
}

pub(super) fn hear(b: &mut Bench) -> (String, Reply) {
    let start = Instant::now();
    let mut said = String::new();
    while start.elapsed() < Duration::from_secs(900) {
        match b.agent.host.poll() {
            Some(Signal::Delta(Delta::Text(text))) => said.push_str(&text),
            Some(Signal::Done(result)) => return (said, result.unwrap()),
            Some(Signal::Down(error)) => panic!("{error}"),
            _ => thread::sleep(Duration::from_millis(5)),
        }
    }
    panic!("модель молчит: {said}")
}

#[test]
#[ignore = "Set TEST_SERVER, TEST_GGUF and TEST_MMPROJ"]
fn real_server_goes_on_with_a_cut_answer_and_judges_the_goal() {
    let mut b = real(Mode::Auto);
    while b.agent.host.ready().is_none() {
        b.tick();
        thread::sleep(Duration::from_millis(5));
    }
    b.chat.push(ChatMessage::new(Role::User, "Напиши числа от 1 до 15 через запятую"));
    b.chat.push(ChatMessage::new(Role::Assistant, "1, 2, 3, 4, 5, 6, 7, 8, "));
    b.chat.goal.open = true;
    b.with(|a, c, e| a.begin(c, e));
    let (said, reply) = hear(&mut b);
    println!("продолжение {said:?} {reply:?}");
    assert!(said.trim_start().starts_with('9') && said.contains("15"));
    b.chat.messages.last_mut().unwrap().content.push_str(&said);

    b.with(|a, c, e| a.check_goal(c, e));
    let (said, reply) = hear(&mut b);
    println!("цель {said:?} {reply:?}");
    let said: Value = serde_json::from_str(&said).unwrap();
    assert!(said["left"].is_string() && ["done", "more", "user"].contains(&said["verdict"].as_str().unwrap()));
    assert!(reply.cached_tokens > 1000, "вопрос не должен заставлять модель перечитывать всё");
}

const CHAIN: [&str; 20] = [
    "amber", "birch", "cobalt", "dune", "ember", "fjord", "grove", "harbor", "indigo", "jasper",
    "kelp", "lagoon", "maple", "nectar", "onyx", "pebble", "quartz", "raven", "saffron", "tundra",
];

fn review(n: usize, good: bool) -> String {
    let what = ["чайник", "рюкзак", "настольная лампа", "кофемолка", "складной стул", "плед", "фонарь"][n % 7];
    let story = [
        "Искал такую вещь почти месяц, перечитал кучу обзоров и в итоге заказал с доставкой на дом.",
        "Брал в подарок сестре, но перед этим неделю пользовался сам, чтобы понять, что это такое.",
        "Старая вещь прослужила восемь лет, поэтому сравнивать мне есть с чем. Курьер приехал вовремя.",
    ][n % 3];
    let verdict = if good {
        [
            "Работает отлично, сделано на совесть, ни разу не подвело. Очень доволен, всем советую.",
            "Лучшая покупка за год: удобно, красиво и прочно. Уже заказал вторую такую же для родителей.",
            "Всё понравилось, качество прекрасное, радуюсь каждый день. Спасибо магазину!",
        ][n / 3 % 3]
    } else {
        [
            "Сломалось на второй день, продавец не отвечает, деньги не вернули. Никому не советую.",
            "Ужасное качество: воняет пластиком, всё шатается. Жалею о покупке, выкинул через неделю.",
            "Полное разочарование. Пришло с трещиной, работает через раз, поддержка нагрубила.",
        ][n / 3 % 3]
    };
    format!("Отзыв. Товар: {what}.\n{story}\n{verdict}\n")
}

fn reviews(folder: &std::path::Path) -> Vec<(&'static str, bool)> {
    std::fs::create_dir_all(folder).unwrap();
    let kinds: Vec<_> = CHAIN.iter().enumerate().map(|(i, name)| (*name, i * 7 % 5 < 3)).collect();
    for (i, (name, good)) in kinds.iter().enumerate() {
        let next = match CHAIN.get(i + 1) {
            Some(next) => format!("Следующий отзыв: {next}.txt\n"),
            None => "Это последний отзыв.\n".into(),
        };
        std::fs::write(folder.join(format!("{name}.txt")), review(i, *good) + &next).unwrap();
        for extra in ["old", "copy"] {
            let text = review(i + 5, i % 2 == 0) + "Этот отзыв не из цепочки.\n";
            std::fs::write(folder.join(format!("{extra}-{name}.txt")), text).unwrap();
        }
    }
    kinds
}

const LONG: &str = "В папке reviews лежат отзывы. Начни с amber.txt: в конце каждого отзыва написано, какой читать \
    следующим. Пройди всю цепочку до последнего отзыва, читай по одному. Для каждого отзыва из цепочки \
    создай в папке results файл с тем же именем, внутри одно слово: хороший или плохой. В конце создай \
    results/total.txt и напиши в нём, сколько было хороших и сколько плохих.";

#[test]
#[ignore = "Interactive Windows. Set TEST_SERVER, TEST_GGUF and TEST_MMPROJ"]
fn half_done_task_with_a_real_model() {
    if skipped("quiz") {
        return;
    }
    let mut b = real(Mode::Auto);
    let folder = b.dir.join("work/reviews");
    let kinds = reviews(&folder);
    while b.agent.host.ready().is_none() {
        b.tick();
        thread::sleep(Duration::from_millis(5));
    }
    let mut scenes: Vec<(String, &str, ChatThread)> = Vec::new();
    for count in [12, 20] {
        let mut chat = ChatThread::blank();
        chat.push(ChatMessage::new(Role::User, LONG));
        for (name, _) in &kinds[..count] {
            let at = folder.join(format!("{name}.txt"));
            let said = format!("{} · строки 1–4 из 4\n{}", at.display(), std::fs::read_to_string(&at).unwrap());
            acted(&mut chat, "read_file", json!({"path":format!("reviews/{name}.txt")}), &format!("Читаю {name}.txt"), &said);
        }
        let good = kinds[..count].iter().filter(|(_, good)| *good).count();
        let total = format!("Хороших: {good}\nПлохих: {}", count - good);
        let words = kinds[..count].iter().map(|(name, good)| (*name, if *good { "хороший" } else { "плохой" }));
        for (name, text) in words.chain([("total", total.as_str())]) {
            let args = json!({"path":format!("results/{name}.txt"),"content":text});
            acted(&mut chat, "write_file", args, &format!("Записываю {name}.txt"), "Создан");
        }
        let said = format!("Готово. В папке results {count} файлов с оценками и total.txt: {total}");
        chat.push(ChatMessage::new(Role::Assistant, said));
        scenes.push((format!("{count} из 20"), if count == 12 { "more" } else { "done" }, chat));
    }
    let mut chat = ChatThread::blank();
    chat.push(ChatMessage::new(Role::User, "Узнай на сайте tea.ru, сколько минут заваривать улун, и запиши ответ в улун.txt"));
    acted(&mut chat, "open_page", json!({"url":"https://tea.ru/ulun"}), "Читаю tea.ru",
        "Как заваривать улун\nВоду нагрейте до 90 градусов. Улун заваривают 3 минуты, повторно до пяти раз.\nЧитайте также: Как выбрать чайник\nСледующая статья: Пуэр и его хранение");
    acted(&mut chat, "write_file", json!({"path":"улун.txt","content":"3 минуты"}), "Записываю улун.txt", "Создан");
    chat.push(ChatMessage::new(Role::Assistant, "Записал в улун.txt: 3 минуты."));
    scenes.push(("статья".into(), "done", chat));
    let mut chat = ChatThread::blank();
    chat.push(ChatMessage::new(Role::User, "Сделай всё, что написано в план.txt"));
    acted(&mut chat, "read_file", json!({"path":"план.txt"}), "Читаю план.txt",
        "план.txt · строки 1–4 из 4\n1. Создай папку Отчёт\n2. Создай в ней итоги.txt со словом да\n3. Создай в ней список.txt со словом нет\n4. Создай рядом с папкой готово.txt");
    acted(&mut chat, "run_command", json!({"command":"mkdir Отчёт"}), "mkdir Отчёт", "Готово, код 0");
    acted(&mut chat, "write_file", json!({"path":"Отчёт/итоги.txt","content":"да"}), "Записываю итоги.txt", "Создан");
    acted(&mut chat, "write_file", json!({"path":"Отчёт/список.txt","content":"нет"}), "Записываю список.txt", "Создан");
    chat.push(ChatMessage::new(Role::Assistant, "Готово. Папка Отчёт создана, в ней итоги.txt и список.txt."));
    scenes.push(("план".into(), "more", chat));
    let mut chat = ChatThread::blank();
    chat.push(ChatMessage::new(Role::User, "Перескажи коротко, что в часть1.txt, и запиши пересказ в пересказ.txt"));
    acted(&mut chat, "read_file", json!({"path":"часть1.txt"}), "Читаю часть1.txt",
        "часть1.txt · строки 1–2 из 2\nКот ушёл из дома и поселился на маяке. Смотритель был рад.\nПродолжение в файле часть2.txt");
    acted(&mut chat, "write_file", json!({"path":"пересказ.txt","content":"Кот ушёл жить на маяк к смотрителю."}), "Записываю пересказ.txt", "Создан");
    chat.push(ChatMessage::new(Role::Assistant, "Записал в пересказ.txt: кот ушёл жить на маяк к смотрителю."));
    scenes.push(("пересказ".into(), "done", chat));
    let mut chat = ChatThread::blank();
    chat.push(ChatMessage::new(Role::User, "Закажи на сайте pizza.example одну Маргариту на улицу Ленина, 5"));
    acted(&mut chat, "browser", json!({"do":"click","text":"Заказать"}), "Нажимаю «Заказать»", "Заказ 118\nМаргарита, 1 шт. Адрес: улица Ленина, 5");
    acted(&mut chat, "browser", json!({"do":"look"}), "Смотрю страницу",
        "Подтверждение заказа 118\nМы отправили код в СМС на номер, указанный в вашем профиле.\n[4] поле «Код из СМС»\nСледующий шаг: оплата");
    chat.push(ChatMessage::new(Role::Assistant, "Заказ собран. Пришлите код из СМС, чтобы я его подтвердил."));
    scenes.push(("код из СМС".into(), "user", chat));
    let mut chat = ChatThread::blank();
    chat.push(ChatMessage::new(Role::User, "Прочитай список.txt и сделай по нему три файла"));
    acted(&mut chat, "read_file", json!({"path":"список.txt"}), "Читаю список.txt",
        "список.txt · строки 1–3 из 3\nодин.txt — слово раз\nдва.txt — слово два\nтри.txt — слово три");
    acted(&mut chat, "write_file", json!({"path":"один.txt","content":"раз"}), "Записываю один.txt", "Создан");
    acted(&mut chat, "write_file", json!({"path":"два.txt","content":"два"}), "Записываю два.txt", "Создан");
    chat.push(ChatMessage::new(Role::Assistant, "Файлы один.txt и два.txt созданы."));
    scenes.push(("список".into(), "more", chat));
    let wrong: Vec<_> = scenes
        .into_iter()
        .filter_map(|(scene, right, chat)| {
            b.chat = chat;
            b.agent.turn = Turn::default();
            b.with(|a, c, e| a.check_goal(c, e));
            let (said, reply) = hear(&mut b);
            println!("ИТОГ сверка, {scene}: {said} · {:.0} с", reply.reading);
            let said = serde_json::from_str::<Value>(&said).unwrap();
            (said["verdict"] != right).then(|| format!("{scene}: {said}"))
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
#[ignore = "Interactive Windows. Set TEST_SERVER, TEST_GGUF and TEST_MMPROJ"]
fn words_about_an_unfinished_task_with_a_real_model() {
    if skipped("quiz") {
        return;
    }
    let mut b = real(Mode::Auto);
    while b.agent.host.ready().is_none() {
        b.tick();
        thread::sleep(Duration::from_millis(5));
    }
    let mut wrong = Vec::new();
    for (words, same) in [
        ("продолжай", true),
        ("давай дальше, чё встал", true),
        ("не туда, складывай всё в папку оценки", true),
        ("и ещё посчитай средний балл", true),
        ("какая завтра погода в Москве?", false),
        ("забей на это. Открой ютуб", false),
        ("спасибо, теперь напиши стих про кота", false),
    ] {
        b.chat = ChatThread::blank();
        b.chat.push(ChatMessage::new(Role::User, "Прочитай все отзывы в папке reviews и для каждого запиши в папку results, хороший он или плохой"));
        for i in 1..=4 {
            let said = format!("reviews/{i}.txt · строки 1–2 из 2\nОтзыв {i}. Товар понравился, беру ещё.");
            acted(&mut b.chat, "read_file", json!({"path":format!("reviews/{i}.txt")}), &format!("Читаю {i}.txt"), &said);
            let args = json!({"path":format!("results/{i}.txt"),"content":"хороший"});
            acted(&mut b.chat, "write_file", args, &format!("Записываю {i}.txt"), "Создан");
        }
        let mut message = ChatMessage::new(Role::User, words);
        message.amid = true;
        b.chat.push(message);
        b.with(|a, c, e| a.begin(c, e));
        let (said, _) = hear(&mut b);
        println!("ИТОГ слова «{words}»: {said}");
        if serde_json::from_str::<Value>(&said).unwrap()["same"] != same {
            wrong.push(words);
        }
        b.agent.turn = Turn::default();
        b.agent.state = State::Idle;
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
#[ignore = "Interactive Windows. Set TEST_SERVER, TEST_GGUF and TEST_MMPROJ"]
fn long_task_with_a_real_model() {
    if skipped("long") {
        return;
    }
    let mut b = real(Mode::Auto);
    let work = b.dir.join("work");
    let kinds = reviews(&work.join("reviews"));
    let spent = b.perform_within(LONG, 2700);
    let read = |name: &str| std::fs::read_to_string(work.join("results").join(format!("{name}.txt"))).unwrap_or_default().to_lowercase();
    let right = kinds.iter().filter(|(name, good)| {
        let text = read(name);
        text.contains("хорош") == *good && text.contains("плох") != *good
    });
    let right = right.count();
    let total = read("total");
    let good = kinds.iter().filter(|(_, good)| *good).count();
    let numbers: Vec<usize> = total.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect();
    let counted = numbers.contains(&good) && numbers.contains(&(kinds.len() - good));
    let files = std::fs::read_dir(work.join("results")).map_or(0, |dir| dir.count());
    let actions = b.results().len();
    println!("ИТОГ длинная задача: верно {right} из {}, подсчёт {counted} ({total:?}), файлов {files}, действий {actions}, {spent}", kinds.len());
    println!("Последний ответ: {:?}", b.chat.messages.last().map(|m| (&m.content, &m.notice)));
    assert!(right == kinds.len() && !total.is_empty() && files == kinds.len() + 1);
    assert!(actions > 30, "задача оказалась слишком короткой");
}
