use crate::storage::ToolCall;
use serde_json::Value;
use std::{
    collections::HashSet,
    hash::{DefaultHasher, Hash, Hasher},
};

const WARN: usize = 3;
const STOP: usize = 6;
const CHECK: usize = 12;
const LIMIT: usize = 36;
const FEW: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Advice {
    Go,
    Check,
    Warn,
    Stop,
}

#[derive(Default)]
pub struct Watch {
    seen: HashSet<u64>,
    places: HashSet<String>,
    last: String,
    stale: usize,
    looks: usize,
    old: bool,
}

impl Watch {
    pub fn step(&mut self, call: &ToolCall, result: &str, changed: bool, pictured: bool) -> Advice {
        let text = format!("{} {}", call.name, call.arguments);
        let near = alike(&text, &self.last) > 0.85;
        self.last = text;
        let words: HashSet<_> = words(result).collect();
        let new = words.iter().filter(|w| !self.seen.contains(w)).count() as f32
            / words.len().max(1) as f32;
        self.seen.extend(&words);
        self.old = false;
        let same = call.name == "run_command" && near && words.len() >= FEW && new < 0.1;
        if changed && !same {
            self.looks = 0;
            self.stale = self.stale.saturating_sub(2);
            return Advice::Go;
        }
        let unseen = place(call).is_some_and(|at| self.places.insert(at)) || pictured;
        if unseen && call.name == "read_file" {
            self.stale = self.stale.saturating_sub(1);
            return Advice::Go;
        }
        self.looks += 1;
        let long = self.looks > LIMIT;
        if unseen && !long {
            self.stale = self.stale.saturating_sub(1);
        } else if words.len() >= FEW || long {
            self.old = new < 0.1 || (near || long) && new < 0.35;
            if self.old {
                self.stale += 1;
                if self.stale == WARN {
                    return Advice::Warn;
                }
            } else {
                self.stale = self.stale.saturating_sub(1);
            }
        }
        if self.stale >= STOP {
            Advice::Stop
        } else if self.looks.is_multiple_of(CHECK) {
            Advice::Check
        } else {
            Advice::Go
        }
    }

    pub fn old(&self) -> bool {
        self.old
    }

    pub fn restart(&mut self) {
        (self.stale, self.looks) = (0, 0);
        self.last.clear();
    }
}

pub fn mark(call: &ToolCall, result: &str, picture: Option<usize>) -> u64 {
    let mut hasher = DefaultHasher::new();
    (&call.name, &call.arguments, result, picture).hash(&mut hasher);
    hasher.finish()
}

pub fn worded(call: &ToolCall, result: &str, picture: Option<usize>) -> u64 {
    mark(call, &result.replace(|c: char| c.is_ascii_digit(), ""), picture)
}

pub fn view(result: &str, picture: Option<usize>) -> u64 {
    mark(&ToolCall::default(), result, picture)
}

fn place(call: &ToolCall) -> Option<String> {
    let key = match call.name.as_str() {
        "read_file" | "list_files" => "path",
        "open_page" => "url",
        _ => return None,
    };
    let fields: Value = serde_json::from_str(&call.arguments).ok()?;
    let filled = |key: &str| fields[key].as_str().is_some_and(|text| !text.is_empty());
    let searches = call.name == "list_files" && (filled("find") || filled("text"));
    fields[key].as_str().filter(|_| !searches).map(|at| at.replace('\\', "/").to_lowercase())
}

fn words(text: &str) -> impl Iterator<Item = u64> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().nth(2).is_some()).map(|w| {
        let mut hasher = DefaultHasher::new();
        w.to_lowercase().hash(&mut hasher);
        hasher.finish()
    })
}

fn alike(a: &str, b: &str) -> f32 {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let short = a.len().min(b.len());
    let start = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let end = a.iter().rev().zip(b.iter().rev()).take(short - start).take_while(|(x, y)| x == y).count();
    (start + end) as f32 / a.len().max(b.len()).max(1) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, arguments: String) -> ToolCall {
        ToolCall { id: String::new(), name: name.into(), arguments }
    }

    #[test]
    fn a_query_that_only_grows_is_stopped() {
        let mut watch = Watch::default();
        let page = "нашлось 30: носки мужские тёплые | гель для душа | кассеты для бритвы | салфетки";
        let mut query = "юбка".to_owned();
        let mut advice = Vec::new();
        for i in 0..10 {
            query += "_ручка";
            let script = format!("$url = 'https://shop/search?text='; $page = Load $url{}{query}", "x".repeat(200));
            advice.push(watch.step(&call("run_command", script), &format!("{query} {page} {i}"), false, false));
        }
        assert_eq!(advice[..4], [Advice::Go, Advice::Go, Advice::Go, Advice::Warn]);
        assert_eq!(advice[6], Advice::Stop);
    }

    #[test]
    fn different_ways_to_the_same_answer_are_noticed_too() {
        let mut watch = Watch::default();
        let page = "alpha beta gamma delta epsilon zeta eta theta";
        let advice: Vec<_> = ["Get-Content a", "type a | more", "cat ./a", "[IO.File]::ReadAllText('a')"]
            .iter()
            .map(|script| watch.step(&call("run_command", (*script).into()), page, false, false))
            .collect();
        assert_eq!(advice[3], Advice::Warn);
    }

    #[test]
    fn honest_work_is_not_disturbed() {
        let mut watch = Watch::default();
        for i in 0..11 {
            let text: String = (0..20).map(|w| format!("слово{i}x{w} ")).collect();
            let args = format!("{{\"path\":\"C:\\\\Проект\\\\src\\\\часть{i}.rs\"}}");
            assert_eq!(watch.step(&call("read_file", args), &text, false, false), Advice::Go, "{i}");
        }
        let mut watch = Watch::default();
        for i in 0..11 {
            let args = format!("Copy-Item a{i} b{i}");
            assert_eq!(watch.step(&call("run_command", args), "Готово, код 0\n(вывода нет)", false, false), Advice::Go);
        }
        let mut watch = Watch::default();
        let errors = "error in main.rs line ten: expected semicolon found brace";
        for i in 0..20 {
            assert_eq!(watch.step(&call("edit_file", format!("правка {i}")), "Изменён", true, false), Advice::Go);
            assert_eq!(watch.step(&call("run_command", "cargo build".into()), errors, false, false), Advice::Go);
        }
    }

    #[test]
    fn writing_code_by_commands_is_work_but_the_same_failure_is_not() {
        let mut watch = Watch::default();
        for i in 0..60 {
            let script = format!("Set-Content часть{i}.py 'print({i})'");
            assert_eq!(watch.step(&call("run_command", script), "Готово, код 0\n(вывода нет)", true, false), Advice::Go, "{i}");
        }
        let said = "Traceback line ten in module main: undefined name result";
        let advice: Vec<_> = (0..7)
            .map(|i| {
                let script = format!("Set-Content main.py '{}{i}'; python main.py", "код ".repeat(60));
                watch.step(&call("run_command", script), said, true, false)
            })
            .collect();
        assert_eq!((advice[0], advice[3], advice[6]), (Advice::Go, Advice::Warn, Advice::Stop));
    }

    #[test]
    fn similar_files_are_worth_reading_but_only_once() {
        let mut watch = Watch::default();
        let mut read = |i: usize| {
            let call = call("read_file", format!("{{\"path\":\"отзыв{i}.txt\"}}"));
            watch.step(&call, "отзыв покупателя: всё хорошо, доставка быстрая, спасибо магазину", false, false)
        };
        assert!((0..100).all(|i| read(i) == Advice::Go));
        assert!((0..100).any(|_| read(5) == Advice::Stop));
    }

    #[test]
    fn a_growing_counter_is_not_news() {
        let click = call("browser", "{\"do\":\"click\",\"element_index\":27}".into());
        let (first, second) = ("Корзина (45)", "Корзина (46)");
        assert_ne!(mark(&click, first, None), mark(&click, second, None));
        assert_eq!(worded(&click, first, None), worded(&click, second, None));
        assert_ne!(worded(&click, first, None), worded(&click, "Каталог (45)", None));
    }

    #[test]
    fn a_window_that_only_draws_is_watched_by_its_pictures() {
        let look = call("look", "{}".into());
        let frame = "window_id=7 game.exe Игра, Система, Свернуть, Развернуть, Закрыть";
        assert_ne!(worded(&look, frame, Some(1)), worded(&look, frame, Some(2)));
        let mut watch = Watch::default();
        assert!((0..20).all(|_| !matches!(watch.step(&look, frame, false, true), Advice::Warn | Advice::Stop)));
        assert!((0..20).any(|_| watch.step(&look, frame, false, false) == Advice::Stop));
        let mut watch = Watch::default();
        assert!((0..LIMIT * 2).any(|_| watch.step(&look, frame, false, true) == Advice::Stop), "живая заставка не вечный повод смотреть");
    }

    #[test]
    fn similar_pages_are_opened_only_for_so_long() {
        let mut watch = Watch::default();
        let mut open = |i: usize| {
            let call = call("open_page", format!("{{\"url\":\"https://shop.ru/item/{i}\"}}"));
            watch.step(&call, "товар дня: скидка, доставка завтра, отзывы, гарантия, купить", false, false)
        };
        let advice: Vec<_> = (0..LIMIT).map(&mut open).collect();
        assert!(advice.iter().all(|a| matches!(a, Advice::Go | Advice::Check)));
        assert_eq!(advice[CHECK - 1], Advice::Check);
        assert!((LIMIT..LIMIT + STOP).any(|i| open(i) == Advice::Stop));
    }

    #[test]
    fn long_looking_around_is_compared_with_the_task() {
        let mut watch = Watch::default();
        let mut look = |i: usize, new: usize| {
            let text: String = (0..9).map(|w| format!("новое{}x{w} ", if w < new { i } else { 0 })).collect();
            watch.step(&call("run_command", format!("{i}{i}{i} совсем другое {i}")), &text, false, false)
        };
        let advice: Vec<_> = (0..LIMIT * 2).map(|i| look(i, 9)).collect();
        assert_eq!((advice[CHECK - 1], advice[CHECK * 2 - 1]), (Advice::Check, Advice::Check));
        assert!(!advice.contains(&Advice::Stop), "новое находится, мешать нечему");
        assert!((100..100 + STOP).any(|i| look(i, 2) == Advice::Stop));
    }
}
