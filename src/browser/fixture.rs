use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

const TEAS: [(&str, &str, u32); 6] = [
    ("sencha", "Сенча, 100 г", 340),
    ("oolong-50", "Молочный улун, 50 г", 390),
    ("oolong-100", "Молочный улун, 100 г", 640),
    ("puer", "Пуэр шу, блин 357 г", 1290),
    ("assam", "Ассам, 100 г", 280),
    ("mint", "Мята сушёная, 50 г", 150),
];

#[derive(Clone)]
pub struct Site {
    pub address: String,
    pub cart: Arc<Mutex<Vec<String>>>,
    /// Что отправили через форму.
    pub saved: Arc<Mutex<Vec<String>>>,
}

struct Ask {
    method: String,
    path: String,
    query: String,
    cookie: String,
    body: String,
}

struct Answer {
    head: String,
    body: String,
}

fn html(body: impl Into<String>) -> Answer {
    Answer { head: "200 OK\r\nContent-Type: text/html; charset=utf-8".into(), body: body.into() }
}

fn moved(to: &str) -> Answer {
    Answer { head: format!("303 See Other\r\nLocation: {to}"), body: String::new() }
}

fn value(form: &str, key: &str) -> String {
    let url = reqwest::Url::parse(&format!("http://a/?{form}")).unwrap();
    let found = url.query_pairs().find(|(name, _)| name == key).map(|(_, value)| value.into_owned());
    found.unwrap_or_default()
}

impl Site {
    pub fn open() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let site = Self { address, cart: Arc::default(), saved: Arc::default() };
        let own = site.clone();
        thread::spawn(move || {
            while let Ok((stream, _)) = listener.accept() {
                let site = own.clone();
                thread::spawn(move || site.serve(stream));
            }
        });
        site
    }

    fn serve(&self, stream: TcpStream) -> Option<()> {
        let mut stream = BufReader::new(stream);
        let mut line = String::new();
        stream.read_line(&mut line).ok()?;
        let (method, rest) = line.split_once(' ')?;
        let (path, query) = rest.split(' ').next()?.split_once('?').unwrap_or((rest.split(' ').next()?, ""));
        let (mut cookie, mut size) = (String::new(), 0);
        loop {
            let mut header = String::new();
            stream.read_line(&mut header).ok()?;
            let Some((name, text)) = header.trim_end().split_once(": ") else { break };
            match name.to_lowercase().as_str() {
                "cookie" => cookie = text.to_owned(),
                "content-length" => size = text.parse().ok()?,
                _ => (),
            }
        }
        let mut body = vec![0; size];
        stream.read_exact(&mut body).ok()?;
        let ask = Ask {
            method: method.to_owned(),
            path: path.to_owned(),
            query: query.to_owned(),
            cookie,
            body: String::from_utf8(body).ok()?,
        };
        let Answer { head, body } = self.answer(&ask);
        let size = body.len();
        let answer = format!("HTTP/1.1 {head}\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n{body}");
        stream.get_mut().write_all(answer.as_bytes()).ok()
    }

    fn answer(&self, ask: &Ask) -> Answer {
        match (ask.method.as_str(), ask.path.as_str()) {
            ("POST", "/login") if value(&ask.body, "pass") == "тайна" => {
                let mut answer = moved("/account");
                if value(&ask.body, "keep") == "1" {
                    answer.head.push_str("\r\nSet-Cookie: who=anna; Max-Age=86400; HttpOnly");
                }
                answer
            }
            (_, "/login") => html(include_str!("fixture/login.html")),
            (_, "/account") if ask.cookie.contains("who=anna") => {
                html("<title>Кабинет</title><h1>Кабинет</h1><p>Здравствуйте, Анна! Заказов: 3")
            }
            (_, "/account") => moved("/login"),
            (_, "/form") => html(include_str!("fixture/form.html")),
            (_, "/tabs") => html(include_str!("fixture/tabs.html")),
            (_, "/parts") => html(include_str!("fixture/parts.html")),
            (_, "/inner") => html(include_str!("fixture/inner.html")),
            (_, "/long") => html(long()),
            (_, "/slow") => {
                thread::sleep(Duration::from_millis(1200));
                let said = reqwest::Url::parse(&format!("http://a/?{}", ask.query)).unwrap();
                let said = said.query_pairs().next().map(|(text, _)| text.into_owned()).unwrap_or_default();
                self.saved.lock().unwrap().push(said.clone());
                html(format!("Сохранено: {said}"))
            }
            (_, "/report") => Answer {
                head: "200 OK\r\nContent-Type: text/csv\r\nContent-Disposition: attachment; filename=\"tea-report.csv\"".into(),
                body: "чай;340\n".into(),
            },
            ("POST", "/add") => {
                self.cart.lock().unwrap().push(value(&ask.body, "id"));
                html(self.cart.lock().unwrap().len().to_string())
            }
            (_, "/cart") => html(self.basket()),
            (_, "/") => html(self.shop("Популярное", |tea| tea.2 < 380)),
            (_, "/search") => {
                let query = value(&ask.query, "q").to_lowercase();
                // Как в настоящих магазинах, окончания слов не важны.
                let stem = |word: &str| word.chars().take(4).collect::<String>();
                html(self.shop("Поиск", |tea| query.split_whitespace().all(|word| tea.1.to_lowercase().contains(&stem(word)))))
            }
            (_, path) if path.starts_with("/tea/") => html(self.shop("Чай", |tea| path.ends_with(tea.0))),
            _ => Answer { head: "404 Not Found\r\nContent-Type: text/plain".into(), body: String::new() },
        }
    }

    fn header(&self, title: &str) -> String {
        format!(
            "<!doctype html><meta charset='utf-8'><title>{title}</title>\
             <header><a href='/'><b>Чайная лавка</b></a> <a href='/about'>О нас</a> \
             <a href='/pay'>Оплата и доставка</a> <a href='/shops'>Магазины</a> <a href='/blog'>Статьи</a> \
             <form action='/search' style='display:inline'><input name='q' placeholder='Искать чай'>\
             <button>Найти</button></form> \
             <a href='/cart'>Корзина (<span id='count'>{}</span>)</a></header>",
            self.cart.lock().unwrap().len()
        )
    }

    fn shop(&self, title: &str, fits: impl Fn(&(&str, &str, u32)) -> bool) -> String {
        let mut page = self.header("Чайная лавка");
        page.push_str(&format!("<h1>{title}</h1>"));
        let found: Vec<_> = TEAS.iter().filter(|tea| fits(tea)).collect();
        if found.is_empty() {
            page.push_str("<p>Ничего не нашлось");
        }
        for (id, name, price) in found {
            page.push_str(&format!(
                "<div class='card'><h3><a href='/tea/{id}'>{name}</a></h3><p>{price} ₽ <s>{} ₽</s></p>\
                 <button data-id='{id}' onclick='add(this)'>В корзину</button></div>",
                price + 90
            ));
        }
        page.push_str(
            "<footer><p>Доставка по городу от 2 000 ₽ бесплатно</footer>\
             <div style='position:fixed;bottom:0;background:#fff'>Мы используем куки \
             <button onclick='this.parentElement.remove()'>Понятно</button></div><script>\
             async function add(button) { \
             const answer = await fetch('/add', { method: 'POST', body: new URLSearchParams({ id: button.dataset.id }) }); \
             count.textContent = await answer.text(); button.textContent = 'В корзине'; }</script>",
        );
        page
    }

    fn basket(&self) -> String {
        let cart = self.cart.lock().unwrap().clone();
        let mut page = self.header("Корзина");
        page.push_str("<h1>Корзина</h1>");
        let mut total = 0;
        for id in &cart {
            let (_, name, price) = TEAS.iter().find(|tea| tea.0 == id).unwrap();
            total += price;
            page.push_str(&format!("<p>{name} — {price} ₽ <button>Удалить</button>"));
        }
        page + &format!("<p>Итого {total} ₽<p><button>Оформить заказ</button>")
    }
}

fn long() -> String {
    let mut page = String::from("<title>Список</title><h1>Длинный список</h1>");
    for i in 1..=300 {
        page.push_str(&format!("<p>Строка {i}: подробности лежат <a href='/tea/{i}'>в разделе {i}</a>"));
    }
    page + "<div id='more'></div><script>\
            new IntersectionObserver(seen => { \
            if (seen[0].isIntersecting && !more.textContent) more.innerHTML = '<p>Подгружено при прокрутке'; \
            }).observe(more)</script><p>Подвал"
}
