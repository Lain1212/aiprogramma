//! Следит, чтобы модель не ходила по кругу. Маленькая модель легко копирует
//! свой прошлый вызов с крошечной правкой и десятки раз получает одно и то же.
use crate::storage::ToolCall;
use std::{
    collections::HashSet,
    hash::{DefaultHasher, Hash, Hasher},
};

/// Шагов подряд без новых сведений: сначала замечание, потом остановка.
const WARN: usize = 3;
const STOP: usize = 6;
/// Шагов подряд, когда модель только смотрит и ничего не меняет.
const CHECK: usize = 12;
const LIMIT: usize = 36;
/// В коротком результате вроде «Готово» судить о новизне не по чему.
const FEW: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Advice {
    Go,
    /// Давно нет результата: напомнить задачу.
    Check,
    /// Сведения повторяются: просить сменить способ.
    Warn,
    /// Пора объясниться с пользователем.
    Stop,
}

#[derive(Default)]
pub struct Watch {
    /// Слова из всех прошлых результатов.
    seen: HashSet<u64>,
    last: String,
    stale: usize,
    looks: usize,
}

impl Watch {
    /// `changed` — шаг что-то сделал, а не только посмотрел.
    pub fn step(&mut self, call: &ToolCall, result: &str, changed: bool) -> Advice {
        let text = format!("{} {}", call.name, call.arguments);
        let near = alike(&text, &self.last) > 0.85;
        self.last = text;
        let words: HashSet<_> = words(result).collect();
        let new = words.iter().filter(|w| !self.seen.contains(w)).count() as f32
            / words.len().max(1) as f32;
        self.seen.extend(&words);
        if changed {
            self.looks = 0;
            self.stale = self.stale.saturating_sub(2);
            return Advice::Go;
        }
        self.looks += 1;
        if words.len() >= FEW {
            if new < 0.1 || near && new < 0.35 {
                self.stale += 1;
                if self.stale == WARN {
                    return Advice::Warn;
                }
            } else {
                self.stale = self.stale.saturating_sub(1);
            }
        }
        if self.stale >= STOP || self.looks >= LIMIT {
            Advice::Stop
        } else if self.looks % CHECK == 0 {
            Advice::Check
        } else {
            Advice::Go
        }
    }
}

fn words(text: &str) -> impl Iterator<Item = u64> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().nth(2).is_some()).map(|w| {
        let mut hasher = DefaultHasher::new();
        w.to_lowercase().hash(&mut hasher);
        hasher.finish()
    })
}

/// Какая доля текста совпадает с начала и с конца.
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
            advice.push(watch.step(&call("run_command", script), &format!("{query} {page} {i}"), false));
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
            .map(|script| watch.step(&call("run_command", (*script).into()), page, false))
            .collect();
        assert_eq!(advice[3], Advice::Warn);
    }

    #[test]
    fn honest_work_is_not_disturbed() {
        let mut watch = Watch::default();
        // Похожие вызовы, но каждый раз новое содержимое.
        for i in 0..11 {
            let text: String = (0..20).map(|w| format!("слово{i}x{w} ")).collect();
            let args = format!("{{\"path\":\"C:\\\\Проект\\\\src\\\\часть{i}.rs\"}}");
            assert_eq!(watch.step(&call("read_file", args), &text, false), Advice::Go, "{i}");
        }
        // Команды без вывода тоже не повод для тревоги.
        let mut watch = Watch::default();
        for i in 0..11 {
            let args = format!("Copy-Item a{i} b{i}");
            assert_eq!(watch.step(&call("run_command", args), "Готово, код 0\n(вывода нет)", false), Advice::Go);
        }
        // Правка и сборка с теми же ошибками — обычная отладка.
        let mut watch = Watch::default();
        let errors = "error in main.rs line ten: expected semicolon found brace";
        for i in 0..20 {
            assert_eq!(watch.step(&call("edit_file", format!("правка {i}")), "Изменён", true), Advice::Go);
            assert_eq!(watch.step(&call("run_command", "cargo build".into()), errors, false), Advice::Go);
        }
    }

    #[test]
    fn long_looking_around_is_compared_with_the_task() {
        let mut watch = Watch::default();
        let advice: Vec<_> = (0..LIMIT)
            .map(|i| {
                let text: String = (0..9).map(|w| format!("новое{i}x{w} ")).collect();
                watch.step(&call("run_command", format!("{i}{i}{i} совсем другое {i}")), &text, false)
            })
            .collect();
        assert_eq!((advice[CHECK - 1], advice[CHECK * 2 - 1]), (Advice::Check, Advice::Check));
        assert_eq!(advice[LIMIT - 1], Advice::Stop);
        assert_eq!(advice.iter().filter(|a| **a == Advice::Go).count(), LIMIT - 3);
    }
}
