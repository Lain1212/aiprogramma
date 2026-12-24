use super::*;
use crate::agent::proof::ABSENT;

const READY: Ready = Ready { ctx: 12288, vision: false, gpu: true, spills: None, pace: None };

struct Second {
    out: Outbox,
    asked: Box<dyn Fn() -> Option<Value>>,
}

impl Second {
    fn of(host: &mut Host) -> Self {
        let (out, asked) = host.rehearse();
        Self { out, asked: Box::new(asked) }
    }

    fn request(&self) -> Value {
        (self.asked)().expect("запрос к модели")
    }
}

impl Bench {
    fn swift(verdict: Verdict) -> (Self, Second) {
        let mut b = Bench::new(Mode::Ask);
        std::fs::write(b.dir.join("work/a.txt"), "чай 100").unwrap();
        b.agent.scout.model = Some("m.gguf".into());
        b.agent.scout.name = "Быстрая".into();
        b.agent.scout.verdict = Some(verdict);
        b.settle();
        b.agent.gauge.speed = 5.;
        let second = Second::of(&mut b.agent.scout.host);
        b.say("Где чай дешевле?");
        b.call("ask_helpers", json!({"tasks":["Цена чая в a.txt"]}));
        b.tick();
        (b, second)
    }

    fn sends(&mut self, second: &Second, event: Event) {
        second.out.send(event);
        self.tick();
    }

    fn reads(&mut self, second: &Second) -> Value {
        let call = ToolCall { id: "r".into(), name: "read_file".into(), arguments: json!({"path":"a.txt"}).to_string() };
        self.sends(second, Event::Done(Ok(Reply { calls: vec![call], tokens_per_second: 70., ..Reply::default() })));
        let start = Instant::now();
        loop {
            self.tick();
            if let Some(body) = (second.asked)() {
                return body;
            }
            assert!(start.elapsed().as_secs() < 60, "помощник не продолжил");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn writes(&mut self, second: &Second, text: &str) {
        second.out.send(Event::Delta(Delta::Text(text.into())));
        self.sends(second, Event::Done(Ok(Reply { tokens_per_second: 70., ..Reply::default() })));
    }

    fn last(body: &Value) -> String {
        body["messages"].as_array().unwrap().last().unwrap()["content"].to_string()
    }
}

#[test]
fn a_fast_model_reads_beside_the_main_one() {
    let (mut b, second) = Bench::swift(Verdict::Beside(Seat::Card));
    assert!((b.asked)().is_none() && (second.asked)().is_none());
    b.sends(&second, Event::Ready(READY));
    assert!(second.request().to_string().contains("Цена чая"));
    assert_eq!(b.agent.helpers()[0].status(), "Быстрая · Думает");
    assert!(b.reads(&second).to_string().contains("чай 100"));
    b.writes(&second, "Чай стоит 100: «чай 100»");
    let report = Bench::last(&(b.asked)().expect("снова главная"));
    assert!(report.contains("«чай 100» (a.txt)"), "{report}");
    assert_eq!(b.agent.gauge.speed, 5.);
    b.call("ask_helpers", json!({"tasks":["Ещё раз"]}));
    assert!(second.request().to_string().contains("Ещё раз"), "второй раз загружать её незачем");
    b.writes(&second, "Готово");
    (b.asked)().expect("снова главная");
    b.reply("В a.txt");
    assert!(b.agent.idle() && !b.agent.scout.host.running());
}

#[test]
fn the_main_model_steps_aside_and_comes_back() {
    let (mut b, second) = Bench::swift(Verdict::Instead(Seat::Card));
    assert_eq!((b.asked)(), Some(Value::Null));
    assert!(matches!(b.agent.state, State::Waiting) && (second.asked)().is_none());
    b.out.send(Event::Parked(true));
    b.tick();
    assert!(b.agent.host.parked() && b.agent.host.running());
    b.sends(&second, Event::Ready(READY));
    second.request();
    b.reads(&second);
    let main = Second::of(&mut b.agent.host);
    b.writes(&second, "Чай стоит 90: «чай 90»");
    assert!(!b.agent.scout.host.running() && matches!(b.agent.state, State::Waiting));
    assert!(b.agent.host.config().resume && b.agent.host.config().context == 16384);
    main.out.send(Event::Restored);
    b.sends(&main, Event::Ready(Ready { ctx: 16384, ..READY }));
    let body = main.request();
    assert_ne!(body["max_tokens"], 1, "инструкции уже в памяти");
    assert!(Bench::last(&body).contains(ABSENT), "{body}");
    b.writes(&main, "Не знаю");
    assert!(b.agent.idle());
}

#[test]
fn a_model_that_cannot_step_aside_reads_itself() {
    let (mut b, second) = Bench::swift(Verdict::Instead(Seat::Card));
    (b.asked)().expect("просьба уступить место");
    b.out.send(Event::Parked(false));
    b.tick();
    assert!((b.asked)().expect("помощник на главной").to_string().contains("Цена чая"));
    assert_eq!(b.agent.helpers()[0].status(), "Думает");
    b.reply("Не нашёл.");
    assert_ne!((b.asked)().expect("снова главная")["max_tokens"], 1);
    assert!((second.asked)().is_none());
}

#[test]
fn a_lost_fast_model_is_replaced_by_the_main_one() {
    for event in [Event::Fell, Event::Exited("Не поместилась".into())] {
        let (mut b, second) = Bench::swift(Verdict::Beside(Seat::Processor));
        b.sends(&second, Event::Ready(READY));
        second.request();
        let before = b.reads(&second);
        second.out.send(Event::Delta(Delta::Text("Чай".into())));
        b.sends(&second, event);
        let body = (b.asked)().expect("тот же вопрос главной");
        assert_eq!(body["messages"], before["messages"]);
        b.reply("Чай стоит 100");
        (b.asked)().expect("снова главная");
        b.call("ask_helpers", json!({"tasks":["Ещё раз"]}));
        assert!((b.asked)().expect("упавшую больше не зовём").to_string().contains("Ещё раз"));
    }
}

#[test]
fn stopping_brings_the_main_model_back() {
    let (mut b, second) = Bench::swift(Verdict::Instead(Seat::Card));
    (b.asked)().expect("просьба уступить место");
    b.with(|a, c, _| a.stop(c, "Остановлено"));
    assert!(b.agent.idle());
    let main = Second::of(&mut b.agent.host);
    b.out.send(Event::Parked(true));
    b.tick();
    assert!(!b.agent.host.parked() && b.agent.host.running() && (second.asked)().is_none());
    main.out.send(Event::Restored);
    b.sends(&main, Event::Ready(READY));
    assert!((main.asked)().is_none(), "разговор уже в памяти");

    let (mut b, second) = Bench::swift(Verdict::Instead(Seat::Card));
    b.out.send(Event::Parked(true));
    b.tick();
    b.sends(&second, Event::Ready(READY));
    let main = Second::of(&mut b.agent.host);
    b.with(|a, c, _| a.stop(c, "Остановлено"));
    assert!(b.agent.idle() && !b.agent.host.parked() && !b.agent.scout.host.running());
    b.sends(&main, Event::Ready(READY));
    assert_eq!(main.request()["max_tokens"], 1, "без разговора в памяти инструкции читаются заранее");
}

#[test]
fn a_correction_while_the_models_change_places() {
    let (mut b, second) = Bench::swift(Verdict::Instead(Seat::Card));
    b.out.send(Event::Parked(true));
    b.tick();
    b.with(|a, c, e| a.add(c, e, "не надо", Vec::new()));
    let main = Second::of(&mut b.agent.host);
    b.sends(&second, Event::Ready(READY));
    assert!((second.asked)().is_none());
    main.out.send(Event::Restored);
    b.sends(&main, Event::Ready(READY));
    assert!(main.request().to_string().contains("не надо"));
}

#[test]
fn only_a_model_with_a_fast_partner_is_told_to_hand_over() {
    let mut b = Bench::new(Mode::Ask);
    let told = |b: &mut Bench| {
        let (setup, kit) = b.with(|a, _, env| (a.setup(env), a.kit(env)));
        let known = instructions(&setup, true, "").contains("лёгкая модель");
        let read = kit.iter().find(|tool| tool["function"]["name"] == "read_file").unwrap();
        assert_eq!(read.to_string().contains("ask_helpers"), known);
        known
    };
    assert!(!told(&mut b));
    b.agent.scout.model = Some("m.gguf".into());
    assert!(told(&mut b));
    b.settings.helpers = 0;
    assert!(!told(&mut b));
}

const OFFERS: [(&str, &str, u32, u32); 5] = [
    ("север", "Север-Снаб", 41_300, 12),
    ("восток", "Восток Трейд", 38_900, 6),
    ("юг", "Южный двор", 39_700, 24),
    ("запад", "Западный склад", 44_200, 36),
    ("центр", "Центр поставок", 42_800, 18),
];

fn offer(name: &str, price: u32, months: u32) -> String {
    let filler = "Компания работает на рынке много лет и дорожит каждым клиентом. Склад открыт по будням, \
                  менеджер отвечает на письма в течение рабочего дня. Документы передаются вместе с товаром. ";
    format!(
        "{name}. Коммерческое предложение на десять офисных кресел\n\n{}\n\nСтоимость партии с доставкой \
         составляет {price} рублей.\n\n{}\n\nГарантия на механизм и обивку: {months} месяцев с даты \
         передачи.\n\n{}\n",
        filler.repeat(6),
        filler.repeat(7),
        filler.repeat(5),
    )
}

#[test]
#[ignore = "Set TEST_SERVER, TEST_GGUF and TEST_MMPROJ"]
fn scout_task_with_a_real_model() {
    if skipped("scout") {
        return;
    }
    let mut b = real(Mode::Auto);
    b.agent.scout.model = Some(std::env::var("TEST_SCOUT").unwrap_or_else(|_| b.settings.model_path.clone()).into());
    b.agent.scout.name = "Быстрая".into();
    b.agent.scout.verdict = Some(Verdict::Instead(Seat::Processor));
    for (file, name, price, months) in OFFERS {
        std::fs::write(b.dir.join(format!("work/{file}.txt")), offer(name, price, months)).unwrap();
    }
    let handed = |b: &Bench| b.chat.messages.iter().flat_map(|m| &m.calls).filter(|c| c.name == "ask_helpers").count();
    println!("===== простой вопрос\n{}", b.perform("Сколько стоит партия кресел в файле юг.txt?"));
    let simple = (handed(&b), b.chat.messages.last().unwrap().content.clone());
    println!("===== пять файлов\n{}", b.perform_within(
        "В рабочей папке пять предложений: север.txt, восток.txt, юг.txt, запад.txt и центр.txt. \
         У кого самая низкая цена среди тех, кто даёт гарантию не меньше года?",
        1500,
    ));
    let (count, answer) = (handed(&b), b.chat.messages.last().unwrap().content.clone());
    let reports: String = b.results().into_iter().map(|(_, text)| text).collect();
    println!("ИТОГ раздач {count}, придуманных цитат {}, ответ: {answer}", reports.matches(ABSENT).count());
    for reply in &b.agent.host.probe.replies {
        println!("главная: прочла {}, помнила {}, написала {}", reply.prompt_tokens, reply.cached_tokens, reply.answer_tokens);
    }
    for reply in &b.agent.scout.host.probe.replies {
        println!("лёгкая: прочла {}, помнила {}, написала {}", reply.prompt_tokens, reply.cached_tokens, reply.answer_tokens);
    }
    assert_eq!(simple.0, 0, "простой вопрос роздан помощникам");
    assert!(simple.1.replace([' ', '\u{a0}'], "").contains("39700"), "{}", simple.1);
    assert!(count > 0, "пять файлов прочитаны без помощников");
    assert!(answer.to_lowercase().contains("юг") || answer.contains("Южный"), "{answer}");
}
