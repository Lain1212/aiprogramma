use super::{bench::Bench, *};
use crate::{
    chat::{Delta, Reply},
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
    b.desk.tick().unwrap();
    assert_eq!(b.desk.asking().unwrap().title, "mkdir a");
    b.desk.decide(Decision::Deny);
    assert!(b.desk.asking().is_none() && b.desk.agent.idle());
    assert_eq!(b.desk.chat(&id).unwrap().messages.last().unwrap().role, Role::Tool);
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
