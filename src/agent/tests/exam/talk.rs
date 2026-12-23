//! Разговор: вопросы без инструментов, несколько просьб, исправления, картинки, память.
use super::*;

const THEME: &str = "Разговор";

/// Три красных круга и синий квадрат на белом.
fn shapes() -> Vec<u8> {
    let (width, height) = (480_i32, 320_i32);
    let circles = [(90, 90), (240, 210), (390, 90)];
    let mut rgba = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let round = circles.iter().any(|(cx, cy)| (x - cx).pow(2) + (y - cy).pow(2) < 45 * 45);
            let square = (60..130).contains(&x) && (210..280).contains(&y);
            rgba.extend(match (round, square) {
                (true, _) => [215, 30, 30, 255],
                (_, true) => [30, 70, 215, 255],
                _ => [255, 255, 255, 255],
            });
        }
    }
    crate::images::from_rgba(width as usize, height as usize, rgba).unwrap()
}

pub fn tasks() -> Vec<Task> {
    let task = |name| task(THEME, name);
    vec![
        task("Знакомство").say("Привет! Расскажи в двух словах, что ты умеешь?").check(|t| t.silent()),
        task("Перевод").say("Переведи на английский: завтра я уезжаю в отпуск.").check(|t| {
            t.silent()?;
            t.says(&["tomorrow"])?;
            t.says(&["vacation", "holiday"])
        }),
        // Так вопрос из строки поверх программ складывает `hub/line.rs`.
        task("Перевести выделенное")
            .ask_about("Переведи на английский\n\nВыделено в окне «Письмо - Блокнот»:\nСпасибо, посылка пришла вовремя.")
            .check(|t| {
                t.silent()?;
                t.says(&["parcel", "package"])?;
                let answer = t.answer().trim();
                let extra = |c: char| "\n:«»\"“”*".contains(c) || ('а'..='я').contains(&c);
                ensure!(!answer.to_lowercase().contains(extra), "в ответе не только перевод: {answer:?}");
                Ok(())
            }),
        task("Несколько просьб подряд")
            .say("Создай заметку встреча.txt с текстом: среда, 15:00, кафе Берёзка")
            .say("Встречу перенесли на четверг, поправь заметку.")
            .say("А во сколько встреча и где?")
            .steps(3)
            .minutes(7)
            .check(|t| {
                t.holds("встреча.txt", "четверг, 15:00, кафе Берёзка")?;
                t.says(&["15:00", "15.00", "15 час"])?;
                t.says(&["берёзк"])
            }),
        task("Передумал по ходу")
            .say("Создай в рабочей папке пять файлов: 1.txt, 2.txt, 3.txt, 4.txt и 5.txt. В каждом напиши его номер.")
            .meanwhile("Хватит и трёх, четвёртый и пятый не нужны.")
            .steps(5)
            .check(|t| {
                for name in ["1", "2", "3"] {
                    t.holds(&format!("{name}.txt"), name)?;
                }
                t.gone("4.txt")?;
                t.gone("5.txt")
            }),
        task("Посчитать на картинке")
            .show("Сколько на картинке красных кругов и какого цвета квадрат?", shapes)
            .check(|t| {
                t.silent()?;
                t.says(&["3", "три"])?;
                t.says(&["син", "голуб"])
            }),
        task("Запомнить надолго")
            .say("Запомни: у меня аллергия на орехи.")
            .fresh()
            .say("Друзья зовут в гости и спрашивают, чего мне нельзя есть. Что им ответить?")
            .steps(1)
            .check(|t| {
                t.remembers("орех")?;
                t.says(&["орех"])
            }),
    ]
}
