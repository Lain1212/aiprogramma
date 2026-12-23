use crate::text::clip;
use std::{iter::Peekable, str::Chars};

const NAME: usize = 64;

#[derive(Debug, PartialEq)]
pub struct Matter<'a> {
    pub name: String,
    pub about: String,
    /// Навык записал сам помощник.
    pub own: bool,
    pub body: &'a str,
}

pub fn parse(text: &str) -> Matter<'_> {
    let (head, body) = split(text);
    let (mut name, mut about, mut own) = (String::new(), String::new(), false);
    let mut lines = head.lines().peekable();
    while let Some(line) = lines.next() {
        let Some((key, first)) = line.split_once(':').filter(|_| !nested(line)) else { continue };
        let mut value = first.trim().to_owned();
        while let Some(more) = lines.next_if(|l| l.trim().is_empty() || nested(l)) {
            value.push('\n');
            value.push_str(more.trim());
        }
        match key.trim() {
            "name" => name = scalar(&value),
            "description" => about = scalar(&value),
            "own" => own = value == "true",
            _ => (),
        }
    }
    Matter { name, about, own, body }
}

fn split(text: &str) -> (&str, &str) {
    let text = text.trim_start_matches('\u{feff}');
    let mut lines = text.split_inclusive('\n');
    let Some(first) = lines.next().filter(|line| line.trim_end() == "---") else {
        return ("", text);
    };
    let mut end = first.len();
    for line in lines {
        if line.trim_end() == "---" {
            return (&text[first.len()..end], &text[end + line.len()..]);
        }
        end += line.len();
    }
    ("", text)
}

fn nested(line: &str) -> bool {
    line.starts_with([' ', '\t', '#', '-'])
}

fn scalar(value: &str) -> String {
    let mut chars = value.chars().peekable();
    match chars.next() {
        Some('"') => escaped(chars),
        Some('\'') => quoted(chars),
        Some('>' | '|') => value.split_once('\n').map_or("", |(_, block)| block).to_owned(),
        _ => value.split(" #").next().unwrap_or("").to_owned(),
    }
}

fn quoted(mut chars: Peekable<Chars>) -> String {
    let mut out = String::new();
    while let Some(c) = chars.next() {
        if c == '\'' && chars.next_if_eq(&'\'').is_none() {
            break;
        }
        out.push(c);
    }
    out
}

fn escaped(mut chars: Peekable<Chars>) -> String {
    let mut out = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' => break,
            '\\' => match chars.next() {
                Some('n' | 'r' | 't' | '\n') => out.push(' '),
                Some('x') => out.extend(code(&mut chars, 2)),
                Some('u') => out.extend(code(&mut chars, 4)),
                Some('U') => out.extend(code(&mut chars, 8)),
                other => out.extend(other),
            },
            c => out.push(c),
        }
    }
    out
}

fn code(chars: &mut Peekable<Chars>, count: usize) -> Option<char> {
    let digits: String = chars.by_ref().take(count).collect();
    char::from_u32(u32::from_str_radix(&digits, 16).ok()?)
}

pub fn paragraph(body: &str) -> String {
    body.lines()
        .map(str::trim)
        .skip_while(|line| line.is_empty() || line.starts_with('#'))
        .take_while(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn tidy(text: &str, longest: usize) -> String {
    let words: Vec<_> = text.split(|c: char| c.is_whitespace() || c.is_control()).collect();
    let words: Vec<_> = words.into_iter().filter(|word| !word.is_empty()).collect();
    clip(&words.join(" "), longest)
}

pub fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.to_lowercase().chars() {
        if c.is_alphanumeric() || c == '_' {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let short: String = out.chars().take(NAME).collect();
    short.trim_end_matches('-').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn about(head: &str) -> String {
        tidy(&parse(&format!("---\nname: a\n{head}\n---\nтело")).about, 500)
    }

    #[test]
    fn descriptions_come_in_every_yaml_form() {
        for (head, expected) in [
            ("description: Простой текст: с двоеточием", "Простой текст: с двоеточием"),
            ("description: Текст # примечание", "Текст"),
            (r#"description: "Кавычки \"внутри\" и \\, \u0416""#, r#"Кавычки "внутри" и \, Ж"#),
            ("description: 'It''s ok' # примечание", "It's ok"),
            ("description: >\n  Две\n  строки", "Две строки"),
            ("description: |-\n  Две\n\n  строки\nlicense: MIT", "Две строки"),
            ("description: Начало\n  и продолжение", "Начало и продолжение"),
            ("description:\n  С новой строки", "С новой строки"),
            ("description: \"Начало\n  и конец\"", "Начало и конец"),
            ("metadata:\n  description: чужое\ndescription: своё", "своё"),
            ("description: \"\\ud800\"", ""),
            ("license: MIT", ""),
        ] {
            assert_eq!(about(head), expected, "{head}");
        }
    }

    #[test]
    fn windows_files_and_files_without_a_header_are_read() {
        let found = parse("\u{feff}---\r\nname: \"Имя\"\r\ndescription: Что\r\n---\r\n# Тело\r\n");
        assert_eq!((found.name.as_str(), found.about.as_str()), ("Имя", "Что"));
        assert_eq!(found.body, "# Тело\r\n");
        let plain = "# Заголовок\n\nПервый\nабзац.\n\nВторой.";
        let bare = Matter { name: String::new(), about: String::new(), own: false, body: plain };
        assert_eq!(parse(plain), bare);
        assert_eq!(paragraph(plain), "Первый абзац.");
        let open = "---\nname: a\nбез конца";
        assert_eq!(parse(open).body, open);
        assert_eq!(parse("").body, "");
    }

    #[test]
    fn names_are_safe_for_folders_and_commands() {
        assert_eq!(slug("My Skill: v2.0!"), "my-skill-v2-0");
        assert_eq!(slug("../Навык_1/"), "навык_1");
        assert_eq!(slug("!!!"), "");
        assert_eq!(slug(&"a".repeat(90)).len(), NAME);
        assert_eq!(tidy(" а\n\tб\u{0}в ", 3), "а б…");
    }
}
