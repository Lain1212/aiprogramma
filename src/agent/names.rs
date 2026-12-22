//! Небольшая модель иногда теряет букву в незнакомом имени: просили папку
//! «СИСЮЛИ», а создаётся «ИСЮЛИ». Такие имена приложение возвращает к тому,
//! что написал пользователь.
use crate::storage::{ChatMessage, Role};
use std::collections::HashSet;

/// Слова и их места. В JSON обратная черта прячет следующий знак.
fn words(text: &str, json: bool) -> Vec<(usize, &str)> {
    let mut found = Vec::new();
    let mut start = None;
    let mut chars = text.char_indices();
    while let Some((i, c)) = chars.next() {
        if c.is_alphanumeric() || matches!(c, '_' | '-') {
            start.get_or_insert(i);
            continue;
        }
        if let Some(from) = start.take() {
            found.push((from, &text[from..i]));
        }
        if json && c == '\\' {
            chars.next();
        }
    }
    if let Some(from) = start {
        found.push((from, &text[from..]));
    }
    found
}

fn capital(word: &str) -> bool {
    word.chars().any(char::is_alphabetic) && !word.chars().any(char::is_lowercase)
}

/// Похоже на имя, а не на обычное слово, у которого бывают разные формы.
fn name(word: &str) -> bool {
    word.chars().filter(|c| c.is_alphabetic()).count() >= 4
        && word.chars().count() >= 5
        && (capital(word) || word.chars().any(char::is_numeric))
}

/// Всё сообщение набрано заглавными, имена в нём не выделяются.
fn shouting(text: &str) -> bool {
    let all: Vec<_> = words(text, false).into_iter().filter(|(_, w)| w.chars().count() > 2).collect();
    all.len() > 3 && all.iter().filter(|(_, w)| capital(w)).count() * 2 > all.len()
}

/// Одна буква пропала, лишняя или другая. Конец слова не в счёт: там это
/// обычно склонение. Другая цифра — уже другое имя.
fn slip(name: &str, word: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (name.chars().collect(), word.chars().collect());
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a.iter().rev().zip(b.iter().rev()).take_while(|(x, y)| x == y).count();
    let tail = tail.min(a.len().min(b.len()) - head);
    let (left, right) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    tail >= 2
        && left.len().max(right.len()) == 1
        && !left.iter().chain(right).any(|c| c.is_numeric())
}

/// Параметры вызова с исправленными именами, если было что исправить.
pub fn restore(messages: &[ChatMessage], arguments: &str) -> Option<String> {
    let names: HashSet<&str> = messages
        .iter()
        .filter(|m| m.role == Role::User && !shouting(&m.content))
        .flat_map(|m| words(&m.content, false))
        .map(|(_, word)| word)
        .filter(|word| name(word))
        .collect();
    if names.is_empty() {
        return None;
    }
    // Слово, которое модель где-то прочитала, — не ошибка.
    let seen: HashSet<&str> = messages
        .iter()
        .filter(|m| m.role != Role::Assistant)
        .flat_map(|m| words(&m.content, false))
        .map(|(_, word)| word)
        .collect();
    let (mut fixed, mut done) = (String::new(), 0);
    for (at, word) in words(arguments, true) {
        if seen.contains(word) {
            continue;
        }
        let mut near = names.iter().filter(|name| slip(name, word));
        if let (Some(name), None) = (near.next(), near.next()) {
            fixed.push_str(&arguments[done..at]);
            fixed.push_str(name);
            done = at + word.len();
        }
    }
    (done > 0).then(|| fixed + &arguments[done..])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fix(said: &str, arguments: &str) -> String {
        let chat = [ChatMessage::new(Role::User, said)];
        restore(&chat, arguments).unwrap_or_else(|| "как было".into())
    }

    #[test]
    fn a_lost_letter_returns() {
        let task = "Создай папку СИСЮЛИ и в ней СИСЮЛИ.txt";
        assert_eq!(
            fix(task, r#"{"path":"C:\\Work\\ИСЮЛИ\\СИСУЛИ.txt","content":"\nИСЮЛИ"}"#),
            r#"{"path":"C:\\Work\\СИСЮЛИ\\СИСЮЛИ.txt","content":"\nСИСЮЛИ"}"#
        );
        assert_eq!(fix("файл Бабайки2", "mkdir Бабаки2"), "mkdir Бабайки2");
    }

    #[test]
    fn other_words_stay() {
        let same = |said, arguments| assert_eq!(fix(said, arguments), "как было", "{arguments}");
        same("Создай папку СИСЮЛИ", r#"{"path":"СИСЮЛИ"}"#);
        // Склонение, другая цифра, обычное слово, чужое имя.
        same("Собери ОТЧЁТЫ", "ОТЧЁТОВ");
        same("Открой файл2024а", "файл2025а");
        same("Открой папку Москва", "Масква");
        same("Создай папку СИСЮЛИ", "КАРТИНКИ");
        same("Переименуй СИСЮЛИ в ИСЮЛИ", "ИСЮЛИ");
        same("СОЗДАЙ ПАПКУ ДЛЯ ТЕКСТОВ", "ТЕСТОВ");
        // Такая папка уже есть.
        let mut listed = ChatMessage::new(Role::Tool, "ИСЮЛИ\nкот.png");
        listed.tool = None;
        let chat = [ChatMessage::new(Role::User, "Найди СИСЮЛИ"), listed];
        assert_eq!(restore(&chat, "ИСЮЛИ"), None);
    }
}
