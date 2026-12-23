//! Убирает из текста личное: пароли, ключи, почту, телефоны, номера карт и имя папки пользователя.
use std::path::Path;

pub const HIDDEN: &str = "‹скрыто›";
const KEYS: [&str; 11] = [
    "password", "passwd", "passphrase", "pwd", "парол", "token", "secret", "apikey", "api_key", "api-key",
    "authorization",
];
const SHORT: [&str; 6] = ["pin", "пин", "cvv", "cvc", "bearer", "basic"];

pub fn clean(text: &str) -> String {
    numbers(&words(&homeless(text, &crate::paths::home())))
}

/// Вместо личной папки пишет `~`.
fn homeless(text: &str, home: &Path) -> String {
    let home = home.to_string_lossy();
    let forms = [home.to_string(), home.replace('\\', "\\\\"), home.replace('\\', "/")];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let found = forms.iter().filter(|form| form.chars().count() > 3).find_map(|form| start(rest, form));
        match found.filter(|len| !rest[*len..].starts_with(char::is_alphanumeric)) {
            Some(len) => {
                out.push('~');
                rest = &rest[len..];
            }
            None => {
                out.push(first);
                rest = &rest[first.len_utf8()..];
            }
        }
    }
    out
}

/// Сколько байт занимает `what` в начале текста, если большие и маленькие буквы не различать.
fn start(text: &str, what: &str) -> Option<usize> {
    let mut rest = text.chars();
    for c in what.chars() {
        let other = rest.next()?;
        if other != c && !other.to_lowercase().eq(c.to_lowercase()) {
            return None;
        }
    }
    Some(text.len() - rest.as_str().len())
}

fn inner(c: char) -> bool {
    c.is_alphanumeric() || "_-.@+$".contains(c)
}

fn words(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    // Прошлое слово называет секрет, и дальше точно идёт он сам.
    let (mut key, mut firm) = (false, false);
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        if !inner(first) {
            firm |= matches!(first, '=' | ':');
            key &= !matches!(first, '\n' | ';' | '|');
            out.push(first);
            rest = &rest[first.len_utf8()..];
            continue;
        }
        let word = &rest[..rest.find(|c: char| !inner(c)).unwrap_or(rest.len())];
        let whole = match out.chars().next_back().filter(|c| "\"'`".contains(*c)) {
            Some(quote) => rest.find(quote),
            None => rest.find(|c: char| c.is_whitespace() || "\"'`;,&|<>()".contains(c)),
        };
        let taken = if key && (firm || mixed(word)) {
            out.push_str(HIDDEN);
            whole.unwrap_or(rest.len())
        } else {
            out.push_str(if random(word) || mail(word) { HIDDEN } else { word });
            word.len()
        };
        let name = word.trim_start_matches(['-', '$']).to_lowercase();
        let short = SHORT.contains(&name.as_str());
        key = short || KEYS.iter().any(|key| name.contains(key));
        firm = word.starts_with('-') || ["bearer", "basic"].contains(&name.as_str());
        rest = &rest[taken..];
    }
    out
}

fn mixed(word: &str) -> bool {
    word.chars().count() >= 6
        && word.contains(|c: char| c.is_numeric())
        && word.contains(|c: char| c.is_alphabetic())
}

fn random(word: &str) -> bool {
    word.split(|c: char| !c.is_ascii_alphanumeric()).any(|run| {
        let digits = run.bytes().filter(u8::is_ascii_digit).count();
        run.len() >= 20 && digits >= 3 && run.len() - digits >= 3
    })
}

fn mail(word: &str) -> bool {
    word.split_once('@').is_some_and(|(name, host)| {
        !name.is_empty() && name != "git" && host.contains('.') && host.starts_with(char::is_alphanumeric)
    })
}

/// Прячет телефоны, карты и счета: длинные номера, разбитые пробелами, скобками и дефисами.
fn numbers(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(|c: char| c.is_ascii_digit()) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.find(|c: char| !(c.is_ascii_digit() || " -()".contains(c))).unwrap_or(rest.len());
        let run = rest[..end].trim_end_matches([' ', '-', '(', ')']);
        let part = out.ends_with(|c: char| c.is_alphanumeric() || "/\\_.".contains(c))
            || rest[run.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_');
        out.push_str(if personal(run) && !part { HIDDEN } else { run });
        rest = &rest[run.len()..];
    }
    out + rest
}

fn personal(run: &str) -> bool {
    let groups: Vec<_> = run.split(|c: char| !c.is_ascii_digit()).filter(|group| !group.is_empty()).collect();
    let digits: usize = groups.iter().map(|group| group.len()).sum();
    let date = matches!(groups[..], [year, month, day, ..] if (year.len(), month.len(), day.len()) == (4, 2, 2));
    let mobile = digits == 10 && run.starts_with('9');
    (digits >= 11 || mobile) && groups.len() <= 6 && !date
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn personal_things_are_hidden() {
        for (text, expected) in [
            ("curl -H \"Authorization: Bearer abc.def-1\" https://a.ru", "curl -H \"Authorization: ‹скрыто› ‹скрыто›\" https://a.ru"),
            ("login --password qwerty --user anna", "login --password ‹скрыто› --user anna"),
            ("$password = 'мой любимый кот'", "$password = '‹скрыто›'"),
            (r#"{"db_password": "a b", "port": 5432}"#, r#"{"db_password": "‹скрыто›", "port": 5432}"#),
            ("https://a.ru/?token=abc&page=2", "https://a.ru/?token=‹скрыто›&page=2"),
            ("Пароль: солнце, логин в письме", "Пароль: ‹скрыто›, логин в письме"),
            ("пароль qwerty123 не менять", "пароль ‹скрыто› не менять"),
            ("Bearer eyJhbGciOi", "Bearer ‹скрыто›"),
            ("sk-proj-A1b2C3d4E5f6G7h8I9j0 в файле", "‹скрыто› в файле"),
            ("Письмо на ivan.petrov+x@mail.ru отправь", "Письмо на ‹скрыто› отправь"),
            ("Позвони +7 (900) 123-45-67 или 9001234567.", "Позвони +‹скрыто› или ‹скрыто›."),
            ("карта 4276 1234 5678 9010", "карта ‹скрыто›"),
        ] {
            assert_eq!(clean(text), expected);
        }
    }

    #[test]
    fn useful_things_stay() {
        for text in [
            "Введи пароль в поле и нажми Enter",
            "npm install @types/node && git clone git@github.com:a/b.git",
            "Copy-Item отчёт_2026-12-23 14-30-55.xlsx D:\\Архив",
            "https://ozon.ru/product/1234567890123",
            "seq 1 2 3 4 5 6 7 8 9 10 11 12",
            "ffmpeg -i in.mp4 -vf scale=1280:720 -b:v 2500k out.mp4",
        ] {
            assert_eq!(clean(text), text);
        }
    }

    #[test]
    fn the_name_of_the_user_is_not_in_paths() {
        let home = Path::new("C:\\Users\\Анна");
        let clean = |text: &str| homeless(text, home);
        assert_eq!(clean("dir 'c:\\users\\анна\\Desktop'"), "dir '~\\Desktop'");
        assert_eq!(clean("\"C:\\\\Users\\\\Анна\\\\a.txt\" C:/Users/Анна"), "\"~\\\\a.txt\" ~");
        assert_eq!(clean("C:\\Users\\Аннабель"), "C:\\Users\\Аннабель");
    }
}
