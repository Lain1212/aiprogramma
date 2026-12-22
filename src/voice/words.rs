use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

const LONGEST: usize = 900;
const ENOUGH: usize = 24;
const REST: &str = "Остальное на экране.";

#[derive(Clone, Debug, Default)]
pub struct Reader {
    at: usize,
    said: usize,
    fence: bool,
    full: bool,
}

impl Reader {
    pub fn next(&mut self, text: &str, whole: bool) -> Option<String> {
        while !self.full {
            let rest = text.get(self.at..)?;
            let end = piece(rest).or(whole.then_some(rest.len())).filter(|end| *end > 0)?;
            self.at += end;
            let part = rest[..end].trim();
            if part.starts_with("```") || part.starts_with("~~~") {
                self.fence = !self.fence;
                continue;
            }
            let speech = if self.fence { String::new() } else { spoken(part) };
            if speech.is_empty() {
                continue;
            }
            self.said += speech.chars().count();
            if self.said > LONGEST {
                self.full = true;
                return Some(REST.into());
            }
            return Some(speech);
        }
        None
    }
}

fn piece(text: &str) -> Option<usize> {
    let line = text.find('\n').map(|at| at + 1);
    let sentence = text.char_indices().find_map(|(at, c)| {
        let next = at + c.len_utf8();
        let ends = matches!(c, '.' | '!' | '?' | '…')
            && text[next..].starts_with([' ', '\n'])
            && text[..at].chars().count() >= ENOUGH
            && !short(&text[..at]);
        ends.then_some(next)
    });
    match (line, sentence) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

fn short(text: &str) -> bool {
    let word = text.rsplit(|c: char| !c.is_alphanumeric()).next().unwrap_or("");
    word.chars().count() < 3 && !word.is_empty()
}

fn spoken(line: &str) -> String {
    if line.starts_with('|') {
        let cells: Vec<_> = line.split('|').map(str::trim).filter(|c| !c.is_empty()).collect();
        let border = cells.iter().all(|c| c.chars().all(|c| matches!(c, '-' | ':')));
        return if border { String::new() } else { plain(&cells.join(", ")) };
    }
    plain(line)
}

fn plain(markdown: &str) -> String {
    let mut out = String::new();
    let mut hidden = false;
    for event in Parser::new_ext(markdown, Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS) {
        match event {
            Event::Start(Tag::Image { .. } | Tag::HtmlBlock) => hidden = true,
            Event::End(TagEnd::Image | TagEnd::HtmlBlock) => hidden = false,
            Event::Text(text) | Event::Code(text) if !hidden => out.push_str(&text),
            Event::SoftBreak | Event::HardBreak => out.push(' '),
            _ => (),
        }
    }
    let words: Vec<_> = out.split_whitespace().map(address).collect();
    let pronounced = |c: &char| {
        c.is_alphanumeric() || c.is_whitespace() || ".,!?…:;-–—()«»\"'%+/№$€₽&@°".contains(*c)
    };
    let mut text: String = words.join(" ").chars().filter(pronounced).collect();
    if !text.chars().any(char::is_alphanumeric) {
        return String::new();
    }
    text.truncate(text.trim_end_matches([' ', ':', ';', ',', '-', '–', '—']).len());
    if !text.ends_with(['.', '!', '?', '…']) {
        text.push('.');
    }
    text
}

fn address(word: &str) -> String {
    let Some((before, link)) = word.split_once("https://").or_else(|| word.split_once("http://"))
    else {
        return word.to_owned();
    };
    let site = link.split(['/', '?', '#', ')']).next().unwrap_or(link);
    format!("{before}{}", site.trim_start_matches("www."))
}

fn tokens(text: &str) -> Vec<String> {
    text.to_lowercase()
        .replace('ё', "е")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    Yes,
    Always,
    No,
}

const YES: [&str; 17] = [
    "да", "ага", "угу", "давай", "можно", "разрешаю", "разреши", "хорошо", "конечно", "подтверждаю",
    "ок", "окей", "согласен", "согласна", "делай", "yes", "ok",
];
const NO: [&str; 11] = [
    "нет", "не", "нельзя", "запрещаю", "запрети", "отмена", "отмени", "стоп", "стой", "неа", "no",
];
const FILLER: [&str; 10] =
    ["надо", "нужно", "ну", "это", "пожалуйста", "спасибо", "все", "всегда", "на", "я"];
const FIRM: [&str; 3] = ["разрешаю", "разреши", "подтверждаю"];
const STOP: [&str; 9] =
    ["стоп", "хватит", "остановись", "стой", "замолчи", "отмена", "тихо", "прекрати", "достаточно"];

pub fn reply(text: &str) -> Option<Reply> {
    let words = tokens(text);
    let is = |list: &[&str], w: &String| list.contains(&w.as_str());
    let known = |w: &String| is(&YES, w) || is(&NO, w) || is(&FILLER, w);
    if words.is_empty() || words.len() > 5 || !words.iter().all(known) {
        return None;
    }
    if words.iter().any(|w| is(&NO, w)) {
        return Some(Reply::No);
    }
    let always = is(&["все", "всегда"], words.last()?);
    let yes = if always { Reply::Always } else { Reply::Yes };
    words.iter().any(|w| is(&YES, w)).then_some(yes)
}

pub fn firm(text: &str) -> bool {
    tokens(text).iter().any(|w| FIRM.contains(&w.as_str()))
}

pub fn stop(text: &str) -> bool {
    let words = tokens(text);
    words.len() <= 3
        && words.iter().any(|w| STOP.contains(&w.as_str()))
        && words.iter().all(|w| STOP.contains(&w.as_str()) || FILLER.contains(&w.as_str()))
}

const CALLS: [&str; 7] = ["эй", "ок", "окей", "слушай", "привет", "алло", "hey"];

pub fn addressed(text: &str, name: &str) -> Option<String> {
    let name = sound(name);
    if name.is_empty() {
        return None;
    }
    let mut start = 0;
    for _ in 0..3 {
        let rest = &text[start..];
        let from = start + rest.find(char::is_alphanumeric)?;
        let word = &text[from..];
        let end = from + word.find(|c: char| !c.is_alphanumeric()).unwrap_or(word.len());
        let word = text[from..end].to_lowercase();
        if alike(&sound(&word), &name) {
            let task = text[end..].trim_start_matches(|c: char| !c.is_alphanumeric());
            return Some(task.to_owned());
        }
        if !CALLS.contains(&word.as_str()) {
            return None;
        }
        start = end;
    }
    None
}

// Распознавание пишет имя то «Джарвис», то «Jarvis», поэтому сравнивается звучание.
fn sound(word: &str) -> String {
    let mut out = String::new();
    for c in word.to_lowercase().chars() {
        match c {
            'j' => out.push_str("дж"),
            'c' | 'k' | 'q' => out.push('к'),
            'x' => out.push_str("кс"),
            'э' => out.push('е'),
            'ё' => out.push('о'),
            _ => out.push(match c {
                'a' => 'а', 'b' => 'б', 'd' => 'д', 'e' => 'е', 'f' => 'ф', 'g' => 'г', 'h' => 'х',
                'i' | 'y' | 'й' => 'и', 'l' => 'л', 'm' => 'м', 'n' => 'н', 'o' => 'о', 'p' => 'п',
                'r' => 'р', 's' => 'с', 't' => 'т', 'u' => 'у', 'v' | 'w' => 'в', 'z' => 'з',
                other => other,
            }),
        }
    }
    out.retain(char::is_alphanumeric);
    out
}

fn alike(a: &str, b: &str) -> bool {
    let (a, b): (Vec<_>, Vec<_>) = (a.chars().collect(), b.chars().collect());
    let allowed = match b.len() {
        0..4 => 0,
        4..7 => 1,
        _ => 2,
    };
    if a.len().abs_diff(b.len()) > allowed {
        return false;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut corner = std::mem::replace(&mut row[0], i + 1);
        for (j, y) in b.iter().enumerate() {
            let cost = (corner + usize::from(x != y)).min(row[j] + 1).min(row[j + 1] + 1);
            corner = std::mem::replace(&mut row[j + 1], cost);
        }
    }
    row[b.len()] <= allowed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Vec<String> {
        let mut reader = Reader::default();
        std::iter::from_fn(|| reader.next(text, true)).collect()
    }

    #[test]
    fn markdown_becomes_speech() {
        let text = "## Готово\n\nСкрипт падал из-за **опечатки**: папка `Backup`.\n\n```\nrm -rf\n```\n- [сайт](https://a.ru/b)\n- [x] сделано 👍\n\n| Файл | Размер |\n|---|---|\n| a.txt | 5 МБ |\n\nСмотри https://www.ozon.ru/x?y=1";
        assert_eq!(read(text), [
            "Готово.",
            "Скрипт падал из-за опечатки: папка Backup.",
            "сайт.",
            "сделано.",
            "Файл, Размер.",
            "a.txt, 5 МБ.",
            "Смотри ozon.ru.",
        ]);
        assert!(read("🙂\n---\n").is_empty());
    }

    #[test]
    fn sentences_are_read_while_the_answer_is_still_written() {
        let mut reader = Reader::default();
        let full = "Да. Папка создана на рабочем столе, т. е. там, где просили. Внутри файл 1.5 МБ. Конец";
        let mut said = Vec::new();
        for end in full.char_indices().map(|(at, _)| at) {
            said.extend(reader.next(&full[..end], false));
        }
        assert_eq!(said, [
            "Да. Папка создана на рабочем столе, т. е. там, где просили.",
        ]);
        assert_eq!(reader.next(full, true).unwrap(), "Внутри файл 1.5 МБ. Конец.");
        assert_eq!(reader.next(full, true), None);
    }

    #[test]
    fn a_long_answer_is_cut() {
        let said = read(&"Это довольно длинное предложение номер один.\n".repeat(60));
        assert_eq!(said.last().unwrap(), REST);
        assert!(said.len() < 25);
    }

    #[test]
    fn only_a_clear_answer_counts() {
        for text in ["Да.", "Ну да, давай!", "Хорошо, разрешаю", "Ок"] {
            assert_eq!(reply(text), Some(Reply::Yes), "{text}");
        }
        for text in ["Нет.", "Не надо", "Нет, это не нужно", "Отмена!"] {
            assert_eq!(reply(text), Some(Reply::No), "{text}");
        }
        for text in ["", "Да, но в другую папку", "Удали и вторую", "Пожалуйста"] {
            assert_eq!(reply(text), None, "{text}");
        }
        assert_eq!(reply("Да, на всё"), Some(Reply::Always));
        assert!(firm("Да, разрешаю.") && !firm("Да."));
        assert!(stop("Стоп!") && stop("Ну всё, хватит") && !stop("Останови музыку"));
    }

    #[test]
    fn the_name_is_recognised_in_any_spelling() {
        let to = |text| addressed(text, "Джарвис");
        assert_eq!(to("Jarvis, открой блокнот и напиши привет.").as_deref(), Some("открой блокнот и напиши привет."));
        assert_eq!(to("Эй, Джервис! Который час?").as_deref(), Some("Который час?"));
        assert_eq!(to("Jarvis.").as_deref(), Some(""));
        assert_eq!(to("Я вчера смотрел Джарвис"), None);
        assert_eq!(to("Сервис не работает"), None);
        assert_eq!(addressed("Аня, привет", "Аня").as_deref(), Some("привет"));
        assert_eq!(addressed("Оля, привет", "Аня"), None);
        assert_eq!(addressed("привет", " "), None);
    }
}
