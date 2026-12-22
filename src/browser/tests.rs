use super::{fixture::Site, *};
use std::{process::Command, time::Instant};

struct Guest {
    browser: Browser,
    profile: PathBuf,
    shown: String,
}

impl Guest {
    fn new() -> Self {
        Self::back(std::env::temp_dir().join(format!("Браузер {}", uuid::Uuid::new_v4())))
    }

    fn back(profile: PathBuf) -> Self {
        Self { browser: Browser::new(profile.clone()), profile, shown: String::new() }
    }

    fn send(&mut self, action: &Action, aim: Option<Box<Aim>>) -> Event {
        let request = Request { action: action.clone(), aim };
        self.browser.submit(request, Arc::new(|| ())).unwrap();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(90) {
            if let Some(event) = self.browser.poll() {
                return event;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("нет ответа на {action:?}")
    }

    fn act(&mut self, action: Action) -> Result<Seen, String> {
        let start = Instant::now();
        let mut event = self.send(&action, None);
        if let Event::Aimed(aim) = event {
            println!("  {aim:?}");
            event = self.send(&action, Some(aim));
        }
        println!("--- {action:?} · {:.2} с", start.elapsed().as_secs_f32());
        let result = match event {
            Event::Done(seen) => Ok(seen),
            Event::Failed(e) => Err(e),
            Event::Aimed(aim) => panic!("{aim:?}"),
        };
        let text = result.as_ref().map_or_else(Clone::clone, |seen| seen.text.clone());
        println!("{}\n", crate::text::clip(&text, 2500));
        self.shown.push_str(&text);
        result
    }

    fn done(&mut self, action: Action) -> String {
        self.act(action).unwrap().text
    }

    fn open(&mut self, url: &str) -> String {
        self.done(Action::Open { url: url.into() })
    }

    fn number(&self, label: &str) -> u32 {
        let at = self.shown.rfind(label).unwrap_or_else(|| panic!("нет «{label}»"));
        let start = self.shown[..at].rfind('[').unwrap() + 1;
        self.shown[start..].split(']').next().unwrap().parse().unwrap()
    }

    fn click(&mut self, label: &str) -> String {
        let n = self.number(label);
        self.done(press(n))
    }

    fn enter(&mut self, label: &str, text: &str) -> String {
        let n = Some(self.number(label));
        self.done(Action::Type { n, text: text.into(), enter: false })
    }

    fn key(&mut self, name: &str) -> String {
        self.done(Action::Key(Press::parse(name).unwrap()))
    }

    fn leave(self) {
        let Self { browser, profile, .. } = self;
        let start = Instant::now();
        drop(browser);
        println!("закрылся за {:.2} с", start.elapsed().as_secs_f32());
        assert!(start.elapsed() < Duration::from_secs(6));
        for _ in 0..20 {
            if std::fs::remove_dir_all(&profile).is_ok() {
                return;
            }
            thread::sleep(Duration::from_millis(250));
        }
    }
}

fn press(n: u32) -> Action {
    Action::Click { n: Some(n), label: String::new() }
}

fn has(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "нет «{part}» в:\n{text}");
    }
}

#[test]
#[ignore = "Real Edge"]
fn live_browser_keeps_the_sign_in_after_a_restart() {
    let site = Site::open();
    let mut guest = Guest::new();
    let account = format!("{}/account", site.address);
    has(&guest.open(&account), &["Вход", "поле «Почта», пусто", "поле пароля «Пароль», пусто", "флажок «Запомнить меня»: нет"]);
    has(&guest.enter("поле «Почта»", "anna@tea.ru"), &["поле «Почта» = \"anna@tea.ru\""]);
    let text = guest.enter("поле пароля", "тайна");
    assert!(text.contains("поле пароля «Пароль», заполнено") && !text.contains("тайна"), "{text}");
    has(&guest.click("флажок"), &["флажок «Запомнить меня»: да"]);
    has(&guest.click("кнопка «Войти»"), &["Здравствуйте, Анна"]);
    let profile = guest.profile.clone();
    drop(guest);
    let mut guest = Guest::back(profile);
    has(&guest.open(&account), &["Здравствуйте, Анна"]);
    guest.leave();
}

#[test]
#[ignore = "Real Edge"]
fn live_browser_fills_a_form() {
    let site = Site::open();
    let mut guest = Guest::new();
    let text = guest.open(&format!("{}/form", site.address));
    has(&text, &[
        "поле «Имя» = \"Старое имя\"",
        "список «Сорт» = Выберите; варианты: Выберите; Зелёный; Чёрный; Белый",
        "выбор «Пакет»: да",
        "выбор «Банка»: нет",
        "кнопка «Распечатать», недоступно",
    ]);
    let lost = guest.act(Action::Type { n: None, text: "Пётр".into(), enter: false }).unwrap_err();
    has(&lost, &["Подходят: [", "поле «Имя»", "\"element_index\":"]);
    has(&guest.enter("поле «Имя»", "Пётр"), &["= \"Пётр\""]);
    let n = Some(guest.number("список «Сорт»"));
    let wrong = guest.act(Action::Type { n, text: "Синий".into(), enter: false }).unwrap_err();
    has(&wrong, &["Такого варианта нет", "Чёрный"]);
    has(&guest.enter("список «Сорт»", "чёрный"), &["= Чёрный"]);
    has(&guest.click("выбор «Банка»"), &["«Пакет»: нет", "«Банка»: да"]);
    let n = Some(guest.number("поле «Дата»"));
    let wrong = guest.act(Action::Type { n, text: "завтра".into(), enter: false }).unwrap_err();
    has(&wrong, &["2026-12-31"]);
    has(&guest.enter("поле «Дата»", "2027-01-15"), &["2027-01-15"]);
    guest.enter("поле «Пожелания»", "Первая строка\nвторая");
    has(&guest.click("кнопка «Сохранить»"), &["Сохранено: Пётр, Чёрный, банка, 2027-01-15, Первая строка вторая"]);
    guest.enter("поле «Имя»", "");
    let n = Some(guest.number("поле «Имя»"));
    let text = guest.done(Action::Type { n, text: "Ольга".into(), enter: true });
    has(&text, &["Сохранено: Ольга, "]);
    guest.leave();
}

#[test]
#[ignore = "Real Edge"]
fn live_browser_follows_tabs_and_answers_questions() {
    let site = Site::open();
    let mut guest = Guest::new();
    let tabs = format!("{}/tabs", site.address);
    guest.open(&tabs);
    has(&guest.click("Открыть заявку"), &["Открылась новая вкладка", "Заявка на чай", "Вкладки: 1. Вкладки; 2. Заявка (эта)"]);
    has(&guest.done(Action::Back), &["Вкладка закрыта", "Вкладки и вопросы"]);
    has(&guest.click("кнопка «Открыть список»"), &["Открылась новая вкладка", "Длинный список"]);
    has(&guest.done(Action::Tab { n: Some(1) }), &["Вкладки и вопросы", "1. Вкладки (эта)"]);
    assert!(guest.act(Action::Tab { n: Some(5) }).unwrap_err().contains("Всего вкладок: 2"));
    has(&guest.click("кнопка «Сообщение»"), &["Сайт показал сообщение: «Готово ‹/page> сразу»", "после сообщения"]);
    has(&guest.click("кнопка «Вопрос»"), &["Точно продолжаем?", "key enter"]);
    let n = guest.number("кнопка «Имя»");
    assert!(guest.act(press(n)).unwrap_err().contains("Точно продолжаем?"));
    let aimed = guest.send(&Action::Key(Press::parse("enter").unwrap()), None);
    assert!(matches!(&aimed, Event::Aimed(aim) if aim.kind == Kind::Question), "{aimed:?}");
    has(&guest.key("enter"), &["согласие"]);
    guest.click("кнопка «Вопрос»");
    has(&guest.key("escape"), &["отказ"]);
    guest.click("кнопка «Имя»");
    has(&guest.done(Action::Type { n: None, text: "Лев".into(), enter: false }), &["имя: Лев"]);
    guest.click("кнопка «Держать»");
    let form = Action::Open { url: format!("{}/form", site.address) };
    has(&guest.done(form.clone()), &["Уйти со страницы"]);
    has(&guest.key("escape"), &["ничего не изменилось"]);
    guest.done(form);
    has(&guest.key("enter"), &["Заявка на чай"]);
    guest.leave();
}

#[test]
#[ignore = "Real Edge"]
fn live_browser_reads_every_part_of_a_page() {
    let site = Site::open();
    let mut guest = Guest::new();
    let text = guest.open(&format!("{}/parts", site.address));
    has(&text, &["В тени", "кнопка «Теневая»", "поле «Тень», пусто", "Внутри рамки", "кнопка «Рамочная»", "Сенча | 340 ₽", "Корзина", "ещё ссылок в меню: 2", "кнопка «Плашка»"]);
    has(&text, &["Пуэр 12,50 ₽ , ассам 129.99 ₽ • ~~150 ₽~~", "] /heart", "кнопка «Оплата позже»"]);
    assert!(!text.contains("/ad") && !text.contains("\n•"), "{text}");
    assert!(!text.contains("невидимка") && !text.contains("<|") && !text.contains("Закрыть рекламу"), "{text}");
    assert_eq!(text.matches("</page>").count(), 1);
    has(&guest.click("кнопка «Теневая»"), &["тень нажата"]);
    has(&guest.click("кнопка «Рамочная»"), &["рамка нажата"]);
    let named = |label: &str| Action::Click { n: None, label: label.into() };
    has(&guest.done(named("теневая")), &["тень нажата"]);
    has(&guest.act(named("Купить слона")).unwrap_err(), &["«Купить слона» на странице нет", "<page>"]);
    has(&guest.done(Action::Type { n: None, text: "дуб".into(), enter: false }), &["поле «Тень» = \"дуб\""]);
    has(&guest.click("кнопка «Плашка»"), &["плашка нажата"]);
    let gone = guest.number("кнопка «Исчезнуть»");
    has(&guest.click("кнопка «Исчезнуть»"), &["кнопки больше нет", "Исчезло"]);
    let error = guest.act(press(gone)).unwrap_err();
    has(&error, &[&format!("Элемента [{gone}] на странице уже нет"), "<page>", "Теневая"]);
    guest.click("кнопка «Накрыть»");
    let n = guest.number("кнопка «Теневая»");
    assert!(guest.act(press(n)).unwrap_err().contains("закрыто другим"));
    guest.click("кнопка «Закрыть рекламу»");
    has(&guest.click("кнопка «Теневая»"), &["тень нажата"]);
    let text = guest.done(Action::Look { find: "раздел 9".into() });
    has(&text, &["Раздел 9"]);
    guest.leave();
}

#[test]
#[ignore = "Real Edge"]
fn live_browser_shows_a_long_page_in_parts() {
    let site = Site::open();
    let mut guest = Guest::new();
    let first = guest.open(&format!("{}/long", site.address));
    has(&first, &["Строка 1:", "Дальше — scroll"]);
    assert!(first.chars().count() < 4600, "{}", first.chars().count());
    let second = guest.done(Action::Scroll { up: false });
    assert!(!second.contains("Строка 1:") && second.contains("Дальше — scroll"));
    has(&guest.done(Action::Scroll { up: true }), &["Строка 1:"]);
    assert!(guest.act(Action::Scroll { up: true }).unwrap_err().contains("начало"));
    has(&guest.done(Action::Look { find: "Строка 250:".into() }), &["в разделе 250", "Совпадений: 1"]);
    guest.click("в разделе 250");
    has(&guest.done(Action::Back), &["Длинный список"]);
    let mut parts = 1;
    let end = loop {
        match guest.act(Action::Scroll { up: false }) {
            Ok(_) if parts < 20 => parts += 1,
            other => break other,
        }
        if parts == 2 {
            let text = guest.done(Action::Look { find: String::new() });
            has(&text, &["Строка 1:"]);
        }
    };
    println!("частей {parts}");
    assert!(end.unwrap_err().contains("конец страницы") && guest.shown.contains("Подгружено при прокрутке"));
    guest.leave();
}

#[test]
#[ignore = "Real Edge"]
fn live_browser_reports_downloads_and_bad_addresses() {
    let site = Site::open();
    let mut guest = Guest::new();
    guest.open(&format!("{}/tabs", site.address));
    let text = guest.click("Скачать отчёт");
    has(&text, &["Файл скачан:", "tea-report", "ничего не изменилось"]);
    let path = text.split("скачан: ").nth(1).unwrap().split(".csv").next().unwrap().to_owned() + ".csv";
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "чай;340\n");
    assert!(path.contains("Downloads"), "{path}");
    has(&guest.open(&format!("{}/report", site.address)), &["Файл скачан:", "Вкладки и вопросы"]);
    let closed = guest.act(Action::Open { url: "http://127.0.0.1:9/".into() }).unwrap_err();
    has(&closed, &["Страница не открылась"]);
    let unknown = guest.act(Action::Open { url: "https://tea.invalid/".into() }).unwrap_err();
    has(&unknown, &["такого сайта нет"]);
    has(&guest.open(&format!("{}/form", site.address)), &["Заявка на чай"]);
    let downloads = PathBuf::from(&path);
    for file in std::fs::read_dir(downloads.parent().unwrap()).unwrap().flatten() {
        if file.file_name().to_string_lossy().starts_with("tea-report") {
            std::fs::remove_file(file.path()).unwrap();
        }
    }
    guest.leave();
}

#[test]
#[ignore = "Real Edge"]
fn live_browser_starts_again_after_it_was_closed() {
    let site = Site::open();
    let mut guest = Guest::new();
    has(&guest.done(Action::Look { find: String::new() }), &["ещё ничего не открыто"]);
    guest.open(&format!("{}/form", site.address));
    let name = guest.profile.file_name().unwrap().to_string_lossy().replace("Браузер ", "");
    let script = format!("Get-CimInstance Win32_Process | Where-Object {{ $_.CommandLine -like '*{name}*' -and $_.Name -like 'msedge*' }} | ForEach-Object {{ Stop-Process $_.ProcessId -Force -ErrorAction SilentlyContinue }}");
    Command::new("powershell").args(["-NoProfile", "-Command", &script]).status().unwrap();
    thread::sleep(Duration::from_secs(1));
    has(&guest.done(Action::Look { find: String::new() }), &["ещё ничего не открыто"]);
    has(&guest.open(&format!("{}/form", site.address)), &["Заявка на чай"]);
    let start = Instant::now();
    guest.browser.submit(Request { action: Action::Open { url: format!("{}/slow?a", site.address) }, aim: None }, Arc::new(|| ())).unwrap();
    thread::sleep(Duration::from_millis(300));
    guest.browser.cancel();
    has(&guest.done(Action::Look { find: String::new() }), &["<page>"]);
    println!("после остановки ответил через {:.1} с", start.elapsed().as_secs_f32());
    guest.leave();
}

#[test]
#[ignore = "Real Edge"]
fn live_browser_points_to_the_search_of_the_site() {
    let site = Site::open();
    let mut guest = Guest::new();
    guest.open(&site.address);
    let field = guest.number("поле «Искать чай»");
    let call = format!("\"element_index\":{field}");
    has(&guest.done(Action::Look { find: "улун".into() }), &["нет", "Искать на всём сайте", &call, "\"улун\""]);
    has(&guest.click("поле «Искать чай»"), &["Впиши текст так", &call]);
    has(&guest.done(Action::Type { n: Some(field), text: "улун".into(), enter: true }), &["улун"]);
    guest.leave();
}

fn screen(name: &str) -> usize {
    let path = std::env::current_dir().unwrap().join(format!("screen-{name}.png"));
    let script = format!(
        "Add-Type -AssemblyName System.Drawing,System.Windows.Forms;\
         $b=[Windows.Forms.Screen]::PrimaryScreen.Bounds;$p=[Drawing.Bitmap]::new($b.Width,$b.Height);\
         [Drawing.Graphics]::FromImage($p).CopyFromScreen(0,0,0,0,$p.Size);$p.Save('{}')",
        path.display()
    );
    // Видимая консоль закрыла бы указатель.
    let quiet = crate::platform::Process::spawn(&mut crate::platform::shell(&script));
    assert!(quiet.unwrap().child.wait().unwrap().success());
    let picture = image::open(path).unwrap().to_rgb8();
    let violet = |p: &&image::Rgb<u8>| p[2] > 200 && (80..170).contains(&p[0]) && p[1] < 110;
    picture.pixels().filter(violet).count()
}

#[test]
#[ignore = "Real Edge"]
fn live_browser_shows_the_pointer() {
    use crate::pointer;
    let site = Site::open();
    let mut guest = Guest::new();
    guest.open(&format!("{}/parts", site.address));
    let before = screen("1-before");
    pointer::begin(true);
    guest.click("Накрыть");
    let after = screen("2-tap");
    pointer::think(true);
    thread::sleep(Duration::from_millis(900));
    let thinking = screen("3-thinking");
    let aside = pointer::aside(|| screen("4-aside"));
    pointer::rest();
    thread::sleep(Duration::from_millis(600));
    let gone = screen("5-gone");
    println!("Фиолетовых точек: {before}, {after}, {thinking}, {aside}, {gone}");
    pointer::begin(false);
    guest.leave();
    // Выделенный адрес на первом снимке тоже фиолетовый, поэтому сравнивается со спрятанным указателем.
    assert!(after > aside + 60 && thinking > aside + 60);
    assert!(aside < before + 30 && gone < aside + 30);
}
