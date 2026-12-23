use super::*;
use crate::storage::ToolCall;
use chrono::TimeDelta;
use std::time::{Duration, Instant};

fn chat(days: i64, title: &str, talk: &[(&str, &str)]) -> ChatThread {
    let mut chat = ChatThread::blank();
    for (ask, answer) in talk {
        chat.push(ChatMessage::new(Role::User, *ask));
        chat.push(ChatMessage::new(Role::Assistant, *answer));
    }
    chat.title = title.into();
    chat.updated_at -= TimeDelta::days(days);
    chat.messages.iter_mut().for_each(|message| message.created_at -= TimeDelta::days(days));
    chat
}

struct Shelf {
    archive: Archive,
    chats: Vec<ChatThread>,
}

impl Shelf {
    fn new(chats: Vec<ChatThread>) -> Self {
        Self { archive: Archive::default(), chats }
    }

    fn ask(&mut self, asker: &str, query: &str, number: Option<usize>) -> Result<String> {
        let news = self.archive.news(asker, self.chats.iter().filter(|chat| chat.id != asker));
        self.archive.job(asker, news, Wish { query: query.into(), number, elsewhere: "" })()
    }

    fn read(&mut self, asker: &str, number: usize) -> Result<String> {
        self.ask(asker, "", Some(number))
    }

    fn find(&mut self, query: &str) -> String {
        self.ask("новый", query, None).unwrap()
    }

    /// Названия найденных чатов по порядку.
    fn titles(&mut self, query: &str) -> Vec<String> {
        let text = self.find(query);
        let titles = text.lines().filter_map(|line| line.split_once(" · «")?.1.strip_suffix('»'));
        titles.map(str::to_owned).collect()
    }
}

#[test]
fn a_talk_is_found_by_other_forms_of_the_words() {
    let mut shelf = Shelf::new(vec![
        chat(40, "Договор", &[("Проверь договор аренды", "В договоре нет срока, попросите дописать его.")]),
        chat(3, "Ужин", &[("Что приготовить из курицы?", "Запеките курицу с картофелем.")]),
        chat(9, "Машина", &[("Где оформить аренду машины", "Есть три сервиса.")]),
    ]);
    assert_eq!(shelf.titles("что мы решили про договоры аренды?"), ["Договор"]);
    assert_eq!(shelf.titles("арендовал машину"), ["Машина"]);
    assert_eq!(shelf.titles("КУРИЦА"), ["Ужин"]);
    let text = shelf.find("срок договора");
    assert!(text.starts_with(HEAD) && text.contains("Просьба: Проверь договор аренды\nОтвет: В договоре нет срока"), "{text}");
    assert!(shelf.find("марсоход").contains("не нашлось"));
    assert!(shelf.ask("новый", "а что это?", None).is_err());
}

#[test]
fn rare_words_and_fresh_talks_come_first() {
    let mut shelf = Shelf::new(vec![
        chat(400, "Старый отчёт", &[("Собери отчёт по продажам", "Готово, отчёт на столе")]),
        chat(1, "Новый отчёт", &[("Собери отчёт по продажам", "Готово, отчёт на столе")]),
        chat(300, "Отчёт для банка", &[("Собери отчёт для Альфы", "Готово, отчёт на столе")]),
    ]);
    assert_eq!(shelf.titles("отчёт продажи"), ["Новый отчёт", "Старый отчёт"]);
    assert_eq!(shelf.titles("отчёт альфа")[0], "Отчёт для банка");
}

#[test]
fn changes_are_noticed_and_the_own_chat_is_skipped() {
    let mut shelf = Shelf::new(vec![chat(5, "Кот", &[("Как назвать кота", "Барсик")])]);
    let id = shelf.chats[0].id.clone();
    assert_eq!(shelf.titles("кот"), ["Кот"]);
    let news = shelf.archive.news("новый", shelf.chats.iter());
    assert!(news.fresh.is_empty() && news.gone.is_empty(), "второй раз то же самое не копируется");

    shelf.chats[0].push(ChatMessage::new(Role::User, "А попугая?"));
    shelf.chats[0].push(ChatMessage::new(Role::Assistant, "Кеша"));
    assert!(shelf.find("попугай").contains("Ответ: Кеша"));
    shelf.chats[0].title = "Питомцы".into();
    assert_eq!(shelf.titles("питомец"), ["Питомцы"]);
    assert!(shelf.ask(&id, "попугай", None).unwrap().contains("не нашлось"), "себя чат не ищет");
    assert_eq!(shelf.titles("попугай"), ["Питомцы"]);
    shelf.chats.clear();
    assert!(shelf.find("попугай").contains("не нашлось"));
}

#[test]
fn a_found_place_is_read_whole_and_leads_further() {
    let long = format!("{} Пароль от Wi-Fi написан на роутере. {}", "Вода. ".repeat(100), "Ещё. ".repeat(100));
    let mut talk = chat(2, "Дом", &[("Привет", "Здравствуйте"), ("Где пароль от вайфая?", &long), ("Спасибо", "Пожалуйста")]);
    let mut act = ChatMessage::new(Role::Assistant, "Сначала посмотрю настройки");
    act.calls.push(ToolCall::default());
    talk.messages.insert(3, act);
    talk.messages.insert(4, ChatMessage::new(Role::Tool, "сырой вывод команды"));
    let mut added = ChatMessage::new(Role::User, "и от роутера");
    added.added = true;
    talk.messages.insert(5, added);
    let mut shelf = Shelf::new(vec![talk]);

    let text = shelf.find("пароль роутера");
    let answer = text.lines().find_map(|line| line.strip_prefix("Ответ: ")).unwrap();
    assert!(answer.starts_with('…') && answer.contains("Пароль от Wi-Fi написан") && answer.ends_with('…'), "{answer}");
    assert!(answer.chars().count() <= 322);
    let whole = shelf.read("новый", 1).unwrap();
    assert!(whole.contains("Просьба: Где пароль от вайфая?\nи от роутера\n") && whole.contains(long.trim()));
    assert!(whole.contains("[Раньше в том же чате: number=2]") && whole.contains("[Дальше в том же чате: number=3]"));
    assert!(shelf.read("новый", 3).unwrap().contains("Ответ: Пожалуйста"));
    assert!(shelf.read("новый", 9).is_err() && shelf.read("другой", 1).is_err());
    assert!(shelf.ask("новый", "пароль", Some(9)).unwrap().contains("\n1. "), "выдуманный номер не мешает искать");
    for text in ["сырой вывод", "посмотрю настройки"] {
        assert!(shelf.find(text).contains("не нашлось"), "{text}");
    }
}

#[test]
fn thousands_of_chats_are_searched_quickly() {
    let words = ["отчёт", "машина", "рецепт", "перевод", "письмо", "сервер", "картинка", "поездка", "музыка"];
    let chats = (0..3_000).map(|i| {
        let ask = format!("{} номер {i}", words[i % words.len()]);
        let answer = format!("{} и {} ", words[i / 9 % words.len()], words[i / 81 % words.len()]).repeat(20);
        chat(i as i64 % 700, &ask, &[(&ask, &answer), ("Ещё раз", &answer)])
    });
    let mut shelf = Shelf::new(chats.collect());
    shelf.find("отчёт");
    let start = Instant::now();
    let text = shelf.find("письмо номер 2902");
    assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
    assert!(text.lines().nth(2).unwrap().contains("номер 2902"), "{text}");
}
