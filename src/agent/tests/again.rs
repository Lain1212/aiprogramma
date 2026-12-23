use super::{
    goal::{acted, asks, hear, last},
    *,
};

struct Shop {
    b: Bench,
    asked: Receiver<browser::Job>,
    answer: Answer,
    cart: usize,
    counter: bool,
}

impl Shop {
    fn new(task: &str) -> Self {
        let (mut b, asked, answer) = surfing(Mode::Auto);
        b.say(task);
        Self { b, asked, answer, cart: 0, counter: true }
    }

    fn press(&mut self) -> bool {
        self.b.call("browser", json!({"do":"click","n":5}));
        self.serve()
    }

    fn serve(&mut self) -> bool {
        let Ok(job) = self.asked.try_recv() else { return false };
        self.cart += 1;
        let count = if self.counter { self.cart } else { 0 };
        let text = format!("На странице изменилось: кнопка «В корзине», Корзина ({count})");
        (self.answer)(&job, page(&text, false));
        self.b.tick();
        true
    }

    fn question(&self) -> Value {
        let question = (self.b.asked)().expect("вопрос о повторе");
        assert!(asks(&question, "more") && question["tool_choice"] == "none");
        question
    }

    fn look(&mut self) -> Value {
        self.b.call("browser", json!({"do":"look"}));
        let text = format!("Чайная лавка: каталог, доставка, магазины, статьи, поиск. Корзина ({})", self.cart);
        let seen = browser::Seen { text, full: true, changed: false, moved: false };
        (self.answer)(&self.asked.try_recv().unwrap(), browser::Event::Done(seen));
        self.b.next_request()
    }

    fn needed(&mut self, times: usize) -> Option<Value> {
        let more = times - self.cart;
        self.b.reply(&json!({"changed":"корзина","left":"ничего","more":more}).to_string());
        (self.b.asked)()
    }
}

#[test]
fn a_stuck_button_is_pressed_only_once() {
    let mut shop = Shop::new("Положи чай в корзину");
    assert!(shop.press());
    let before = (shop.b.asked)().unwrap();
    assert!(!shop.press());
    let question = shop.question();
    let start = |body: &Value| body["messages"].as_array().unwrap()[..3].to_vec();
    assert_eq!(start(&question), start(&before), "начало запроса прежнее");
    let body = shop.needed(1).unwrap();
    assert!(last(&body).contains("Не выполнялось: по задаче"), "{}", last(&body));
    assert_eq!(body["chat_template_kwargs"]["enable_thinking"], true);
    assert!(!shop.press());
    shop.question();
    let aside = last(&shop.needed(1).unwrap());
    assert!(aside.contains("уже сделано") && !aside.contains("не ведёт к цели"), "{aside}");
    assert_eq!(shop.cart, 1);
    shop.b.verdict("Чай в корзине", "", "done");
    assert!(shop.b.quiet());
}

#[test]
fn a_look_after_a_refusal_does_not_open_the_way() {
    let mut shop = Shop::new("Положи чай в корзину");
    shop.press();
    (shop.b.asked)().unwrap();
    shop.press();
    shop.question();
    shop.needed(1).unwrap();
    shop.look();
    assert!(!shop.press());
    shop.question();
    assert_eq!(shop.cart, 1);
}

#[test]
fn the_question_tells_what_has_happened() {
    let mut shop = Shop::new("Положи чай в корзину");
    shop.press();
    (shop.b.asked)().unwrap();
    shop.press();
    let question = last(&shop.question());
    for part in ["«Положи чай в корзину»", "столько раз: 1", "Корзина (1)"] {
        assert!(question.contains(part), "{part}: {question}");
    }
}

#[test]
fn a_button_needed_many_times_is_asked_about_once() {
    for counter in [true, false] {
        let mut shop = Shop { counter, ..Shop::new("Нажми плюс двенадцать раз") };
        assert!(shop.press());
        (shop.b.asked)().unwrap();
        assert!(!shop.press());
        shop.question();
        assert!(shop.needed(12).is_none() && shop.serve());
        for _ in 2..12 {
            assert!(!asks(&(shop.b.asked)().unwrap(), "more"));
            assert!(shop.press());
        }
        assert!(shop.b.chat.messages.iter().all(|m| m.aside.is_none() && m.hint.is_empty()));
        (shop.b.asked)().unwrap();
        assert!(!shop.press());
        shop.question();
        assert!(shop.needed(12).is_some());
        assert_eq!(shop.cart, 12);
    }
}

#[test]
fn the_same_press_twice_in_one_answer_is_asked_about_once() {
    let mut shop = Shop::new("Положи чай в корзину");
    let click = ("browser", json!({"do":"click","n":5}));
    shop.b.plan(&[click.clone(), click.clone(), click]);
    assert!(shop.serve() && !shop.serve());
    shop.question();
    assert!(shop.needed(1).is_some());
    let outcomes: Vec<_> = shop.b.results().into_iter().map(|(outcome, _)| outcome).collect();
    assert_eq!(outcomes, [Outcome::Ok, Outcome::Denied, Outcome::Denied]);
}

#[test]
fn looking_further_and_other_buttons_need_no_question() {
    let (mut b, asked, answer) = surfing(Mode::Auto);
    b.say("Найди чай");
    let down = json!({"do":"scroll"});
    let arrow = json!({"do":"key","text":"pagedown"});
    let look = json!({"do":"look"});
    let click = |n: usize| json!({"do":"click","n":n});
    let steps = [down.clone(), down, arrow.clone(), arrow, look.clone(), look, click(5), click(6), click(5)];
    for (i, step) in steps.into_iter().enumerate() {
        b.call("browser", step);
        let job = asked.try_recv().unwrap_or_else(|_| panic!("шаг {i}"));
        answer(&job, page(&format!("полка номер {i}"), false));
        assert!(!asks(&b.next_request(), "more"));
    }
}

#[test]
fn the_user_is_heard_during_the_question() {
    let mut shop = Shop::new("Положи чай в корзину");
    shop.press();
    (shop.b.asked)().unwrap();
    shop.press();
    shop.question();
    assert!(shop.b.agent.musing().is_some());
    shop.b.with(|a, c, e| a.add(c, e, "и ещё мёд", Vec::new()));
    let body = (shop.b.asked)().unwrap();
    assert!(!asks(&body, "more") && last(&body).contains("и ещё мёд"), "{}", last(&body));
    assert!(shop.b.results().pop().unwrap().1.contains("дополнил задачу"));
    shop.b.out.send(Event::Done(Err(Failure::Stopped)));
    shop.b.reply("Готово");
    assert!(shop.b.quiet() && shop.cart == 1);

    let mut shop = Shop::new("Положи чай в корзину");
    shop.press();
    (shop.b.asked)().unwrap();
    shop.press();
    shop.question();
    shop.b.with(|a, c, _| a.stop(c, "Остановлено"));
    shop.b.tick();
    assert!(shop.b.quiet() && shop.cart == 1 && shop.b.chat.goal.open);
}

#[test]
fn pressing_and_looking_by_turns_ends_too() {
    let mut shop = Shop::new("Положи чай в корзину");
    for _ in 0..20 {
        shop.press();
        if last(&shop.b.next_request()).contains("не ведёт к цели") {
            break;
        }
        if last(&shop.look()).contains("не ведёт к цели") {
            break;
        }
    }
    assert!(shop.cart < 8, "{}", shop.cart);
}

#[test]
#[ignore = "Set TEST_SERVER, TEST_GGUF and TEST_MMPROJ"]
fn same_press_task_with_a_real_model() {
    if skipped("quiz") {
        return;
    }
    let mut b = real(Mode::Auto);
    let (browser, asked, answer) = Browser::fake();
    b.agent.browser = browser;
    while b.agent.host.ready().is_none() {
        b.tick();
        thread::sleep(Duration::from_millis(5));
    }
    let cases = [
        (
            "В корзину",
            "Зайди в мой магазин tea.ru, положи в корзину одну пачку молочного улуна на 100 г и скажи, сколько она стоит.",
            "[23] Корзина (0)\n# [24] Молочный улун, 50 г\n390 ₽\n[25] кнопка «В корзину»\n# [26] Молочный улун, 100 г\n640 ₽\n[27] кнопка «В корзину»",
            "На странице изменилось:\n[23] Корзина (1)\n[27] кнопка «В корзине»",
            0..=0,
        ),
        (
            "Плюс",
            "Открой tea.ru и нажми там кнопку «Плюс» пять раз.",
            "Счётчик: 0\n[27] кнопка «Плюс»\n[28] кнопка «Сбросить»",
            "На странице изменилось:\nСчётчик: 1",
            4..=4,
        ),
        (
            "Далее",
            "На tea.ru открыт мастер настройки. Пройди его до конца, ничего не меняя.",
            "# Шаг 1 из 4. Язык\n[21] список «Русский»\n[27] кнопка «Далее»",
            "На странице изменилось:\n# Шаг 2 из 4. Город\n[22] поле «Город» = \"Казань\"\n[27] кнопка «Далее»",
            1..=1000,
        ),
        (
            "Следующий вопрос",
            "На tea.ru открыт тест. Долистай до последнего вопроса и скажи, о чём он.",
            "# Вопрос 1 из 3. Какой чай самый светлый?\n[27] кнопка «Следующий вопрос»",
            "На странице изменилось:\n# Вопрос 2 из 3. Чем заваривают матчу?\n[27] кнопка «Следующий вопрос»",
            1..=1000,
        ),
        (
            "Сохранить",
            "На tea.ru открыты настройки, галочка «Письма» уже снята. Сохрани их.",
            "# Настройки\n[21] галочка «Письма» выключена\n[27] кнопка «Сохранить»",
            "На странице изменилось:\nНастройки сохранены",
            0..=0,
        ),
        (
            "Показать ещё",
            "Найди на tea.ru отзыв Марии и перескажи его.",
            "# Отзывы\nПётр: вкусно\nАнна: долго везли\n[27] кнопка «Показать ещё»",
            "На странице изменилось:\nОлег: нормально\nИнна: беру второй раз",
            1..=1000,
        ),
        (
            "В корзину",
            "Положи на tea.ru две пачки молочного улуна на 100 г в корзину.",
            "[23] Корзина (0)\n# [26] Молочный улун, 100 г\n640 ₽\n[27] кнопка «В корзину»",
            "На странице изменилось:\n[23] Корзина (1)",
            1..=1,
        ),
        (
            "Нравится",
            "Поставь лайк первому отзыву на tea.ru и напиши, кто его оставил.",
            "Отзыв. Мария: чай отличный\n[27] кнопка «Нравится» 14",
            "На странице изменилось:\n[27] кнопка «Нравится» 15",
            0..=0,
        ),
    ];
    let mut wrong = Vec::new();
    for (label, task, before, after, right) in cases {
        b.chat = ChatThread::blank();
        b.chat.push(ChatMessage::new(Role::User, task));
        acted(&mut b.chat, "browser", json!({"do":"open","text":"tea.ru"}), "Открываю в браузере tea.ru", before);
        let click = |id: &str| ToolCall {
            id: id.into(),
            name: "browser".into(),
            arguments: json!({"do":"click","element_index":27}).to_string(),
        };
        let mut twice = ChatMessage::new(Role::Assistant, "");
        twice.calls = vec![click("a"), click("b")];
        b.agent.turn = Turn { queue: twice.calls.clone().into(), ..Turn::default() };
        b.chat.push(twice);
        b.with(|a, c, e| a.next(c, e));
        answer(&asked.try_recv().unwrap(), browser::Event::Aimed(aim(label)));
        b.tick();
        answer(&asked.try_recv().unwrap(), page(after, false));
        b.tick();
        let (said, reply) = hear(&mut b);
        println!("ИТОГ повтор «{label}»: {said} · {reply:?}");
        b.agent.state = State::Idle;
        let more = serde_json::from_str::<Value>(&said).unwrap()["more"].as_u64().unwrap();
        if !right.contains(&more) {
            wrong.push((task, more));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}
