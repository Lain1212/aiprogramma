use crate::storage::{ChatMessage, Role};
use std::collections::HashSet;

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

fn name(word: &str) -> bool {
    word.chars().filter(|c| c.is_alphabetic()).count() >= 4
        && word.chars().count() >= 5
        && (capital(word) || word.chars().any(char::is_numeric))
}

fn shouting(text: &str) -> bool {
    let all: Vec<_> = words(text, false).into_iter().filter(|(_, w)| w.chars().count() > 2).collect();
    all.len() > 3 && all.iter().filter(|(_, w)| capital(w)).count() * 2 > all.len()
}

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

/// Перемешала несколько букв длинного имени, но узнать его ещё можно.
fn mangled(name: &str, word: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (name.chars().collect(), word.chars().collect());
    let tail = a.iter().rev().zip(b.iter().rev()).take_while(|(x, y)| x == y).count();
    let digits = a.iter().chain(&b).any(|c| c.is_numeric());
    if digits || !capital(word) || a.len() < 6 || a.len().abs_diff(b.len()) > 1 || tail < 2 {
        return false;
    }
    // Сколько букв стоят в том же порядке.
    let mut row = vec![0; b.len() + 1];
    for x in &a {
        let mut corner = 0;
        for (j, y) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = if x == y { corner + 1 } else { above.max(row[j]) };
            corner = above;
        }
    }
    row[b.len()] * 3 >= a.len().max(b.len()) * 2
}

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
    let seen: HashSet<&str> = messages
        .iter()
        .filter(|m| m.role != Role::Assistant)
        .flat_map(|m| words(&m.content, false))
        .map(|(_, word)| word)
        .collect();
    let (mut fixed, mut done) = (String::new(), 0);
    let written = words(arguments, true);
    // Рядом с верным именем похожее слово, скорее всего, написано нарочно.
    let right = |name: &str| written.iter().any(|(_, word)| *word == name);
    for &(at, word) in &written {
        if seen.contains(word) {
            continue;
        }
        let mut near =
            names.iter().filter(|name| slip(name, word) || mangled(name, word) && !right(name));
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
    fn a_mangled_name_returns_unless_the_right_one_is_near() {
        let task = "Создай папку СИСЮЛИ";
        assert_eq!(fix(task, r#"mkdir \"ИСЙУЛИ\""#), r#"mkdir \"СИСЮЛИ\""#);
        assert_eq!(fix(task, "ИСИЮЛИ"), "СИСЮЛИ");
        assert_eq!(fix(task, "СИСЮЛИ и ИСИЮЛИ"), "как было");
        assert_eq!(fix("Рифма к слову КАПУСТА", "НЕВЕСТА"), "как было");
        assert_eq!(fix("Папка ПРОЕКТ-А1", "ПРЕКОТ-А2"), "как было");
    }

    #[test]
    fn other_words_stay() {
        let same = |said, arguments| assert_eq!(fix(said, arguments), "как было", "{arguments}");
        same("Создай папку СИСЮЛИ", r#"{"path":"СИСЮЛИ"}"#);
        same("Собери ОТЧЁТЫ", "ОТЧЁТОВ");
        same("Открой файл2024а", "файл2025а");
        same("Открой папку Москва", "Масква");
        same("Создай папку СИСЮЛИ", "КАРТИНКИ");
        same("Переименуй СИСЮЛИ в ИСЮЛИ", "ИСЮЛИ");
        same("СОЗДАЙ ПАПКУ ДЛЯ ТЕКСТОВ", "ТЕСТОВ");
        let mut listed = ChatMessage::new(Role::Tool, "ИСЮЛИ\nкот.png");
        listed.tool = None;
        let chat = [ChatMessage::new(Role::User, "Найди СИСЮЛИ"), listed];
        assert_eq!(restore(&chat, "ИСЮЛИ"), None);
    }
}
