use super::{bench::Bench, *};
use crate::{
    chat::{Delta, Failure, Reply},
    plugins,
    runtime::Event,
    storage::{Mode, ToolCall},
};
use serde_json::json;

fn user(text: &str) -> ChatMessage {
    ChatMessage::new(Role::User, text)
}

#[test]
fn a_chat_started_from_afar_does_not_touch_the_open_one() {
    let mut b = Bench::new();
    let id = b.desk.start("", user("привет")).unwrap();
    assert!(b.desk.current.messages.is_empty() && b.desk.working_on(&id) && !b.desk.working_here());
    assert!(b.heard().contains("привет"));
    b.reply("Здравствуйте");
    assert_eq!(b.texts(&id), ["привет", "Здравствуйте"]);
    assert!(b.desk.agent.idle());
    assert_eq!(b.desk.store.load_chats().0[0].messages.len(), 2);

    b.desk.rewrite(&id, 0, user("пока")).unwrap();
    assert!(b.heard().contains("пока"));
    b.reply("До встречи");
    assert_eq!(b.texts(&id), ["пока", "До встречи"]);
    assert_eq!(b.desk.chat(&id).unwrap().title, "пока");

    b.desk.retry(&id).unwrap();
    b.reply("Счастливо");
    assert_eq!(b.texts(&id), ["пока", "Счастливо"]);

    b.desk.delete(&id).unwrap();
    assert!(b.desk.chat(&id).is_none() && b.desk.store.load_chats().0.is_empty());
}

#[test]
fn one_task_at_a_time_but_it_can_be_corrected() {
    let mut b = Bench::new();
    let id = b.desk.start("", user("посчитай")).unwrap();
    b.out.send(Event::Delta(Delta::Text("Считаю".into())));
    b.desk.tick().unwrap();
    let error = b.desk.start("", user("другое")).unwrap_err().to_string();
    assert!(error.contains("занят"), "{error}");
    assert!(b.desk.retry(&id).is_err() && b.desk.rewrite(&id, 0, user("нет")).is_err());
    b.desk.send(&id, user("до ста")).unwrap();
    b.reply(" до десяти");
    assert!(b.desk.working_on(&id), "дополнение должно запустить новый ответ");
    assert!(b.heard().contains("до ста"));
    b.desk.stop("Остановлено");
    assert!(b.desk.agent.idle());
    b.desk.settings.model_path.clear();
    assert!(b.desk.start("", user("привет")).is_err());
    assert_eq!(b.desk.chats.len(), 1, "неудача не оставляет пустых чатов");
}

#[test]
fn a_question_waits_for_the_answer_from_anywhere() {
    let mut b = Bench::new();
    assert_eq!(b.desk.settings.mode, Mode::Ask);
    let id = b.desk.start("", user("создай папку")).unwrap();
    let call = ToolCall {
        id: "1".into(),
        name: "run_command".into(),
        arguments: json!({"command":"mkdir a"}).to_string(),
    };
    b.out.send(Event::Done(Ok(Reply { calls: vec![call], ..Reply::default() })));
    let start = std::time::Instant::now();
    while b.desk.asking().is_none() && start.elapsed().as_secs() < 60 {
        b.desk.tick().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let title = if cfg!(windows) { "Создаст папку a" } else { "mkdir a" };
    assert_eq!(b.desk.asking().unwrap().title, title);
    b.desk.decide(Decision::Deny);
    assert!(b.desk.asking().is_none() && b.desk.agent.idle());
    assert_eq!(b.desk.chat(&id).unwrap().messages.last().unwrap().role, Role::Tool);
}

#[test]
fn a_finished_task_is_undone_by_a_button() {
    let mut b = Bench::new();
    let work = std::env::temp_dir().join(format!("Работа {}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&work).unwrap();
    b.desk.settings.workspace = work.to_string_lossy().into_owned();
    b.desk.settings.mode = Mode::Auto;
    b.warm();
    let read = |name: &str| std::fs::read_to_string(work.join(name)).unwrap_or_else(|_| "нет".into());
    let offer = |b: &Bench, id: &str, last: usize| b.desk.offer(b.desk.chat(id).unwrap(), last);

    let id = b.desk.start("", user("запиши один")).unwrap();
    b.act("write_file", json!({"path":"1.txt","content":"один"}));
    assert_eq!(offer(&b, &id, 2), None, "пока задача идёт, возвращать нечего");
    b.reply("Готово");
    let first = offer(&b, &id, 3).unwrap();
    assert_eq!((first.files, first.done, first.note.as_str()), (1, false, ""));
    assert_eq!(offer(&b, &id, 2), None, "кнопка бывает только в конце задачи");
    let mut same = b.desk.chat(&id).unwrap().clone();
    same.messages.iter_mut().for_each(|message| message.role = Role::Tool);
    assert_eq!(b.desk.offer(&same, 3).as_ref(), Some(&first), "пока чат и журнал прежние, заново не считается");

    b.desk.send(&id, user("запиши два")).unwrap();
    b.act("write_file", json!({"path":"2.txt","content":"два"}));
    b.act("run_command", json!({"command":"mkdir 3"}));
    assert!(b.desk.undo(&id, &first.task).is_err(), "помощник ещё занят");
    b.reply("Готово");
    let last = b.texts(&id).len() - 1;
    assert!(offer(&b, &id, last).unwrap().note.contains("нельзя"));

    while b.request().is_some() {}
    b.desk.undo(&id, &first.task).unwrap();
    b.settle();
    assert!(b.desk.agent.idle() && b.request().is_none(), "модель для этого не нужна");
    assert_eq!((read("1.txt"), read("2.txt")), ("нет".into(), "два".into()));
    let texts = b.texts(&id);
    assert_eq!(texts[last + 1], "Верни, как было до просьбы «запиши один»");
    assert!(texts.last().unwrap().starts_with("Вернул, как было"), "{texts:?}");
    assert!(offer(&b, &id, 3).is_some_and(|offer| offer.files == 0 && offer.done));
    assert!(b.desk.undo(&id, &first.task).is_err(), "второй раз возвращать нечего");

    let second = offer(&b, &id, last).unwrap();
    b.desk.undo(&id, &second.task).unwrap();
    b.settle();
    assert_eq!(read("2.txt"), "нет");
    let saved = b.desk.store.load_chats().0;
    assert!(saved[0].messages.last().unwrap().content.contains("- mkdir 3"));

    b.desk.send(&id, user("что в папке?")).unwrap();
    let body = b.request().unwrap().to_string();
    assert!(body.contains("Верни как было") && body.contains("undo_changes"));
    b.reply("Пусто");

    let copies = b.desk.store.journal.clone();
    assert!(copies.outlook(&id, first.task.parse().unwrap()).is_some());
    b.desk.delete(&id).unwrap();
    assert!(copies.outlook(&id, first.task.parse().unwrap()).is_none());
    std::fs::remove_dir_all(work).unwrap();
}

#[test]
fn a_saved_skill_does_not_change_the_talk_it_came_from() {
    let mut b = Bench::new();
    b.desk.settings.mode = Mode::Auto;
    b.warm();
    let id = b.desk.start("", user("собери отчёт")).unwrap();
    for text in ["раз", "два"] {
        b.act("run_command", json!({"command":format!("echo {text}")}));
    }
    b.reply("Готово");
    let last = b.texts(&id).len() - 1;
    let offer = |b: &Bench, last: usize| b.desk.offer(b.desk.chat(&id).unwrap(), last);
    assert!(offer(&b, last).is_some_and(|offer| offer.teach && offer.files == 0 && offer.note.is_empty()));

    b.desk.send(&id, user(offers::TEACH)).unwrap();
    assert_eq!(offer(&b, last), None, "запомнить можно только последнюю задачу");
    let before = b.last_request();
    b.act("save_skill", json!({"name":"Отчёт","when":"Просят отчёт","steps":"1. Команда раз"}));
    assert!(b.desk.asking().unwrap().danger.is_some());
    b.desk.decide(Decision::Once);
    let after = b.last_request();
    assert_eq!(before["tools"], after["tools"]);
    assert_eq!(before["messages"][0], after["messages"][0]);
    assert!(!before["tools"].to_string().contains("use_skill"));
    b.reply("Запомнил");
    b.desk.tick().unwrap();
    assert!(b.request().is_none(), "инструкции этого чата не перечитываются");
    assert_eq!(offer(&b, b.texts(&id).len() - 1), None, "навык уже записан");

    b.desk.send(&id, user("/отчёт за май")).unwrap();
    let body = b.last_request();
    assert!(body["tools"] == before["tools"] && body["messages"].to_string().contains("Команда раз"));
    b.reply("Готово");

    let new = b.desk.start("", user("привет")).unwrap();
    let body = b.last_request();
    assert!(body["tools"].to_string().contains("use_skill"));
    assert!(body["messages"][0]["content"].as_str().unwrap().contains("- отчёт: Просят отчёт"));
    b.desk.stop("Хватит");

    assert!(b.desk.recipe("отчёт").unwrap().text.contains("echo два"));
    b.desk.switch_skill("отчёт", false).unwrap();
    assert!(b.desk.skills.is_empty() && b.desk.own.skills.len() == 1);
    let recipe = plugins::own::Recipe { about: "Иначе".into(), text: "Так".into() };
    b.desk.correct_skill("отчёт", &recipe).unwrap();
    b.desk.connect(&[]);
    assert!(b.desk.skills.is_empty() && b.desk.recipe("отчёт").unwrap() == recipe);
    b.desk.switch_skill("отчёт", true).unwrap();
    assert_eq!(b.desk.skills[0].about, "Иначе");
    b.desk.remove_skill("отчёт").unwrap();
    assert!(b.desk.skills.is_empty() && b.desk.own.skills.is_empty());
    assert!(b.desk.chat(&new).is_some());
}

#[test]
fn a_new_chat_remembers_the_old_ones() {
    let mut b = Bench::new();
    let old = b.desk.start("", user("Какую краску взять для забора?")).unwrap();
    b.reply("Алкидную, цвет графит");
    let new = b.desk.start("", user("Какой цвет мы выбрали для забора?")).unwrap();
    assert!(b.last_request()["tools"].to_string().contains("search_chats"));
    b.act("search_chats", json!({"query":"цвет забор"}));
    let heard = b.heard();
    assert!(heard.contains("«Какую краску взять для забора?»") && heard.contains("цвет графит"), "{heard}");
    b.reply("Графит");

    b.desk.settings.recall = false;
    b.warm();
    b.desk.send(&new, user("Ещё раз")).unwrap();
    let body = b.last_request();
    assert!(!body["tools"].to_string().contains("search_chats"));
    assert!(!body["messages"][0].to_string().contains("search_chats"));
    b.act("search_chats", json!({"query":"забор"}));
    assert!(b.heard().contains("выключен в настройках"));
    b.reply("Не помню");

    b.desk.settings.recall = true;
    b.warm();
    b.desk.delete(&old).unwrap();
    b.desk.send(&new, user("А теперь?")).unwrap();
    b.last_request();
    b.act("search_chats", json!({"query":"забор"}));
    assert!(b.heard().contains("не нашлось"), "удалённый чат забыт, а свой не ищется");
}

#[test]
fn a_model_shown_once_stays_in_the_list() {
    let mut b = Bench::new();
    let dir = std::env::temp_dir().join(format!("Модели {}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let own = dir.join("своя.gguf");
    std::fs::write(&own, "GGUF").unwrap();
    let name = own.to_string_lossy().into_owned();
    b.desk.settings.model_path = name.clone();
    b.desk.recall_model();
    assert!(b.desk.models.contains(&own) && b.desk.settings.model_path == name);

    b.desk.settings.model_path = "другая.gguf".into();
    b.desk.recall_model();
    b.desk.keep_model(&own);
    assert!(b.desk.models.contains(&own));
    b.desk.store.save_settings(&b.desk.settings).unwrap();
    assert_eq!(b.desk.store.load_settings().models, std::slice::from_ref(&name));

    b.desk.forget_model(&name);
    assert!(!b.desk.models.contains(&own) && own.is_file());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn interrupted_work_can_be_continued() {
    let mut b = Bench::new();
    let id = b.desk.start("", user("покажи папку")).unwrap();
    assert!(story::goal(&b.desk, b.desk.chat(&id).unwrap()).is_none(), "действий ещё не было");
    let call = ToolCall {
        id: "1".into(),
        name: "plan".into(),
        arguments: json!({"done":["начать"],"left":["посмотреть"]}).to_string(),
    };
    b.out.send(Event::Done(Ok(Reply { calls: vec![call], ..Reply::default() })));
    b.desk.tick().unwrap();
    let goal = story::goal(&b.desk, b.desk.chat(&id).unwrap()).unwrap();
    assert_eq!((goal.text.as_str(), goal.paused), ("покажи папку", false));
    assert_eq!(goal.points, [("начать".to_owned(), true), ("посмотреть".to_owned(), false)]);
    assert!(goal.progress().starts_with("1 из 2"));
    assert!(!b.desk.interrupted(&id) && b.desk.resume(&id).is_err());

    b.desk.stop("Остановлено");
    b.out.send(Event::Done(Err(Failure::Stopped)));
    b.desk.tick().unwrap();
    assert!(b.desk.interrupted(&id));
    assert!(story::goal(&b.desk, b.desk.chat(&id).unwrap()).unwrap().paused);
    let saved = b.desk.store.load_chats().0;
    assert!(saved.iter().any(|chat| chat.id == id && chat.goal.open), "после перезапуска тоже видно");

    b.desk.resume(&id).unwrap();
    assert!(b.desk.working_on(&id) && b.heard().contains("Записано"));
    b.reply("Папка пустая");
    b.reply("{\"left\":\"\",\"verdict\":\"done\"}");
    assert!(b.desk.agent.idle() && !b.desk.interrupted(&id) && b.desk.resume(&id).is_err());
    assert!(story::goal(&b.desk, b.desk.chat(&id).unwrap()).is_none());
}

#[test]
fn a_simple_question_is_not_a_goal() {
    let mut b = Bench::new();
    let id = b.desk.start("", user("что в папке?")).unwrap();
    b.act("list_files", json!({"path":"."}));
    let shown = |b: &Bench| story::goal(&b.desk, b.desk.chat(&id).unwrap());
    let resumable = |b: &Bench| story::resumable(&b.desk, b.desk.chat(&id).unwrap());
    assert!(shown(&b).is_none() && !resumable(&b));
    b.desk.stop("Остановлено");
    b.out.send(Event::Done(Err(Failure::Stopped)));
    b.desk.tick().unwrap();
    assert!(shown(&b).is_none() && resumable(&b));
    b.desk.send(&id, user("а в загрузках?")).unwrap();
    assert!(!b.heard().contains("wants"), "лишнего вопроса модели нет");
}

#[test]
fn a_goal_is_set_and_dropped_by_the_user() {
    let mut b = Bench::new();
    b.desk.settings.mode = Mode::Auto;
    let mut message = user("что в папке?");
    message.aimed = true;
    let id = b.desk.start("", message).unwrap();
    let shown = |b: &Bench| story::goal(&b.desk, b.desk.chat(&id).unwrap());
    assert!(shown(&b).is_some_and(|goal| goal.rest().is_none()));
    b.act("list_files", json!({"path":"."}));
    b.reply("Папка пустая");
    b.reply("{\"left\":\"посмотреть загрузки\",\"verdict\":\"more\"}");
    assert_eq!(shown(&b).unwrap().rest().unwrap(), "Доделываю: посмотреть загрузки");
    b.desk.stop("Остановлено");
    b.out.send(Event::Done(Err(Failure::Stopped)));
    b.desk.tick().unwrap();
    assert_eq!(shown(&b).unwrap().rest().unwrap(), "Осталось: посмотреть загрузки");
    b.desk.aim(&id, false).unwrap();
    assert!(shown(&b).is_none() && !b.desk.interrupted(&id));

    b.desk.send(&id, user("спасибо")).unwrap();
    b.reply("Пожалуйста");
    assert!(b.desk.agent.idle() && shown(&b).is_none(), "следующая просьба снова обычная");
}

#[test]
fn words_after_a_stop_go_on_with_the_same_task() {
    let mut b = Bench::new();
    let id = b.desk.start("", user("создай папку")).unwrap();
    b.act("plan", json!({"done":[],"left":["создать"]}));
    b.desk.stop("Остановлено");
    b.out.send(Event::Done(Err(Failure::Stopped)));
    b.desk.tick().unwrap();
    b.desk.send(&id, user("продолжай")).unwrap();
    let heard = b.heard();
    assert!(heard.contains("создай папку") && heard.contains("продолжай"), "{heard}");
    b.reply("{\"wants\":\"продолжить\",\"same\":true}");
    assert!(b.desk.working_on(&id) && b.heard().contains("Пользователь написал это, пока ты работал"));
    let goal = story::goal(&b.desk, b.desk.chat(&id).unwrap()).unwrap();
    assert_eq!((goal.text.as_str(), goal.points.len()), ("создай папку / продолжай", 1));
}
