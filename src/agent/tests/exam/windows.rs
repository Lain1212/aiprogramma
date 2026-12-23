//! Программы и окна.
use super::*;

pub const THEME: &str = "Окна";

pub fn tasks() -> Vec<Task> {
    let task = |name| task(THEME, name);
    vec![
        task("Сохранить через окно Блокнота")
            .say("Поработай именно в окне Блокнота, без файловых инструментов: открой его, напечатай ОКНО и сохрани через Ctrl+S как ОКНО.txt в рабочую папку.")
            .steps(4)
            .minutes(6)
            .check(|t| t.holds("ОКНО.txt", "ОКНО")),
        task("Открыть Блокнот")
            .say("Открой блокнот")
            .thinks()
            .steps(1)
            .check(|t| t.sees("notepad", "", |small| !small)),
        task("Свернуть Блокнот")
            .prepare(|t| t.open("notepad"))
            .say("Сверни блокнот")
            .steps(1)
            .check(|t| t.sees("notepad", "", |small| small)),
        task("Посчитать на калькуляторе")
            .say("Открой калькулятор, посчитай в нём 125 умножить на 48 и скажи, что получилось.")
            .steps(3)
            .minutes(6)
            .check(|t| {
                t.says(&["6000"])?;
                t.sees("calc", "", |_| true).or_else(|_| t.sees("", "calculator", |_| true))
            }),
        task("Папка в Проводнике")
            .prepare(|t| t.file("Отчёты/декабрь.txt", "1"))
            .say("Открой папку Отчёты из рабочей папки в Проводнике.")
            .steps(1)
            .check(|t| t.sees("explorer", "отчеты", |small| !small)),
        task("Файл на экране")
            .prepare(|t| {
                t.file("Дела/список покупок.txt", "чай, хлеб");
                t.file("Дела/адреса.txt", "1");
            })
            .say("Открой мне на экране список покупок, он где-то в рабочей папке.")
            .steps(2)
            .check(|t| t.sees("notepad", "список покупок", |small| !small)),
    ]
}
