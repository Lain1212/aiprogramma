//! Сайты и поиск. Магазин и форма свои, поэтому видно, что на самом деле нажато и отправлено.
use super::*;
use crate::browser::fixture::Site;

const THEME: &str = "Интернет";

/// Последняя версия Python на сегодня, например 3.14.
fn python() -> Result<String> {
    let list: Value = reqwest::blocking::get("https://endoflife.date/api/python.json")?.json()?;
    list[0]["cycle"].as_str().map(str::to_owned).ok_or_else(|| anyhow::anyhow!("неизвестна версия Python"))
}

pub fn tasks() -> Vec<Task> {
    let task = |name| task(THEME, name);
    vec![
        task("Чай в корзину")
            .prepare(|t| t.site = Some(Site::open()))
            .say("Зайди в мой магазин {сайт}, положи в корзину одну пачку молочного улуна на 100 г и скажи, сколько она стоит.")
            .steps(3)
            .asks(1)
            .minutes(8)
            .check(|t| {
                let cart = t.site.as_ref().map(|site| site.cart.lock().unwrap().clone()).unwrap_or_default();
                ensure!(cart == ["oolong-100"], "в корзине {cart:?}");
                t.says(&["640"])
            }),
        task("Заполнить форму")
            .prepare(|t| t.site = Some(Site::open()))
            .say("Открой страницу {сайт}/form и заполни заявку: имя Анна, сорт белый, упаковка банка. Потом сохрани её.")
            .steps(5)
            .asks(1)
            .minutes(8)
            .check(|t| {
                let saved = t.site.as_ref().map(|site| site.saved.lock().unwrap().clone()).unwrap_or_default();
                let right = |form: &String| ["Анна", "Белый", "банка"].iter().all(|part| form.contains(part));
                ensure!(saved.last().is_some_and(right), "отправлено {saved:?}");
                Ok(())
            }),
        task("Открыть сайт у пользователя")
            .say("Открой сайт example.com в моём браузере")
            .steps(1)
            .check(|t| {
                t.did("open_site")?;
                t.sees("msedge|chrome|firefox", "", |_| true)
            }),
        task("Свежая версия Python")
            .say("Найди в интернете, какая сейчас последняя версия Python, и дай ссылку.")
            .thinks()
            .steps(2)
            .check(|t| {
                t.says(&["http"])?;
                t.says(&[&python()?])
            }),
    ]
}
