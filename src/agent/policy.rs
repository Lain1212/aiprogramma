use crate::{
    browser::{Action, Aim, Kind, local},
    paths::{desktop, home},
};
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Risk {
    Free,
    Ask,
    Danger(&'static str),
}

#[derive(Clone, Debug)]
pub struct Places {
    pub workspace: PathBuf,
    open: Vec<PathBuf>,
    system: Vec<PathBuf>,
}

impl Places {
    pub fn new(workspace: &str, pictures: &str) -> Self {
        let chosen = Path::new(workspace.trim());
        let workspace =
            if chosen.is_absolute() && chosen.is_dir() { chosen.to_owned() } else { desktop() };
        let mut open = vec![workspace.clone(), desktop()];
        open.extend(Some(PathBuf::from(pictures)).filter(|p| p.is_absolute()));
        for name in ["Documents", "Downloads", "Pictures", "Videos", "Music"] {
            open.push(home().join(name));
            if let Some(cloud) = std::env::var_os("OneDrive") {
                open.push(Path::new(&cloud).join(name));
            }
        }
        let system = ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramData"]
            .into_iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
            .chain([crate::paths::runtime()])
            .collect();
        Self { workspace, open, system }
    }

    pub fn read(&self, path: &Path) -> Risk {
        let real = real(path);
        if secret(path) || secret(&real) {
            Risk::Danger("Здесь могут лежать пароли или ключи")
        } else if self.open.iter().any(|p| inside(&real, p))
            || inside(&real, &crate::paths::plugins())
        {
            Risk::Free
        } else {
            Risk::Ask
        }
    }

    pub fn write(&self, path: &Path) -> Risk {
        let real = real(path);
        if secret(path) || secret(&real) {
            return Risk::Danger("Здесь могут лежать пароли или ключи");
        }
        if self.system.iter().any(|p| inside(&real, p)) {
            return Risk::Danger("Это системная папка");
        }
        if inside(&real, &crate::paths::plugins()) {
            return Risk::Danger("Меняет плагин, по инструкциям которого работает модель");
        }
        let parts = lower(&real).join("/");
        if ["programs/startup", "windowspowershell", "documents/powershell"]
            .iter()
            .any(|s| parts.contains(s))
        {
            return Risk::Danger("Файлы отсюда запускаются сами при входе в систему");
        }
        if self.open.iter().any(|p| inside(&real, p)) {
            Risk::Ask
        } else {
            Risk::Danger("Это вне рабочей папки и личных папок")
        }
    }
}

/// Переписка и настройки приложения, в том числе другой его копии.
pub fn inner(path: &Path) -> bool {
    let (path, data) = (real(path), crate::paths::data());
    let named = |path: &Path, name: &str| path.file_name().is_some_and(|own| own.eq_ignore_ascii_case(name));
    let copy = |data: &&Path| named(data, "data") && data.join("settings.json").is_file() && data.join("chats").is_dir();
    let closed = |data: &Path| inside(&path, data) && !inside(&path, &data.join("images"));
    closed(&data) || path.ancestors().find(copy).is_some_and(closed)
}

/// Профиль собственного браузера.
pub fn profile(path: &Path) -> bool {
    inside(&real(path), &crate::paths::browser())
}

const BROWSERS: [&str; 6] =
    ["\\edge", "\\chrome", "\\chromium", "\\vivaldi", "brave-browser", "yandexbrowser"];
const LOGINS: [&str; 4] =
    ["opera software\\opera", "firefox\\profiles", "cookies.sqlite", "key4.db"];

/// Профили обычных браузеров: в них пароли и входы.
pub fn logins(path: &Path) -> bool {
    let text = path.to_string_lossy().to_lowercase().replace('/', "\\");
    let has = |words: &[&str]| words.iter().any(|word| text.contains(word));
    has(&LOGINS) || text.contains("\\user data") && has(&BROWSERS)
}

/// Внутри папки лежат пароли, ключи или входы в сайты.
pub fn holds_secrets(folder: &Path) -> bool {
    const KEYS: [&str; 6] = [".ssh", ".aws", ".azure", ".gnupg", ".kube", ".docker"];
    const LOCAL: [&str; 6] = ["Google/Chrome", "Microsoft/Edge", "Yandex/YandexBrowser", "BraveSoftware", "Vivaldi", "Chromium"];
    const ROAMING: [&str; 4] = ["Mozilla/Firefox", "Opera Software", "Telegram Desktop", "Microsoft/Protect"];
    let home = home();
    let apps = home.join("AppData");
    let keys = KEYS.iter().map(|name| home.join(name));
    let local = LOCAL.iter().map(|name| apps.join("Local").join(name));
    let roaming = ROAMING.iter().map(|name| apps.join("Roaming").join(name));
    keys.chain(local).chain(roaming).any(|place| inside(&real(&place), folder))
}

/// В произвольном тексте назван путь в такое место.
pub fn names(text: &str, place: fn(&Path) -> bool) -> bool {
    super::judge::named(text, crate::paths::root(), false).iter().any(|path| place(path))
}

/// Пользователь сам назвал папку приложения.
pub fn invited(messages: &[crate::storage::ChatMessage]) -> bool {
    messages.iter().any(|m| m.role == crate::storage::Role::User && names(&m.content, inner))
}

fn lower(path: &Path) -> Vec<String> {
    path.components()
        .filter(|c| !matches!(c, Component::Prefix(_) | Component::RootDir))
        .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
        .collect()
}

pub(super) fn real(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut base = path;
    loop {
        if let Ok(found) = base.canonicalize() {
            return rest.iter().rev().fold(found, |p, name| p.join(name));
        }
        let (Some(parent), Some(name)) = (base.parent(), base.file_name()) else {
            return path.to_owned();
        };
        rest.push(name.to_owned());
        base = parent;
    }
}

pub(super) fn inside(real_path: &Path, base: &Path) -> bool {
    let text = |p: &Path| p.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase();
    let (path, base) = (text(real_path), text(&real(base)));
    !base.is_empty()
        && path
            .strip_prefix(&base)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['\\', '/']))
}

fn secret(path: &Path) -> bool {
    let parts = lower(path);
    let folder = parts.iter().any(|p| {
        matches!(
            p.as_str(),
            ".ssh"
                | ".aws"
                | ".azure"
                | ".gnupg"
                | ".kube"
                | ".docker"
                | ".password-store"
                | "credentials"
                | "protect"
                | "vault"
                | "user data"
                | "tdata"
                | "keychains"
        )
    }) || parts.windows(2).any(|p| p == ["firefox", "profiles"]);
    let name = parts.last().map_or("", String::as_str);
    folder
        || name == ".env"
        || name.starts_with(".env.")
        || ["id_rsa", "id_ed25519", "id_ecdsa", "ntuser.dat"].iter().any(|s| name.starts_with(s))
        || [".pem", ".key", ".pfx", ".p12", ".kdbx", ".ppk", ".ovpn"]
            .iter()
            .any(|s| name.ends_with(s))
        || matches!(
            name,
            ".git-credentials"
                | ".netrc"
                | "_netrc"
                | ".npmrc"
                | ".pypirc"
                | "login data"
                | "cookies"
                | "wallet.dat"
                | "credentials.json"
        )
}

pub fn visit(url: &str) -> Risk {
    if local(url) {
        Risk::Danger("Это адрес этого компьютера или домашней сети, например роутера")
    } else {
        Risk::Ask
    }
}

pub fn touch(action: &Action, aim: &Aim) -> Risk {
    if aim.kind == Kind::Question {
        return Risk::Danger("Сайт просит подтвердить действие");
    }
    match action {
        Action::Click { .. } => press(aim),
        Action::Type { .. } if aim.secret => {
            Risk::Danger("Это поле для пароля, данных карты или кода из сообщения")
        }
        Action::Type { enter: true, .. } => submit(aim),
        Action::Type { .. } if aim.search => Risk::Free,
        Action::Key(key) if key.presses() && aim.kind == Kind::Field => submit(aim),
        Action::Key(key) if key.presses() => press(aim),
        Action::Type { .. } | Action::Key(_) => Risk::Ask,
        _ => Risk::Free,
    }
}

fn submit(aim: &Aim) -> Risk {
    if aim.many {
        return Risk::Danger("Enter здесь может отправить написанное");
    }
    match deed(&aim.submit) {
        _ if aim.card => Risk::Danger(CARD),
        Some(why) => Risk::Danger(why),
        None if aim.search => Risk::Free,
        None => Risk::Ask,
    }
}

fn press(aim: &Aim) -> Risk {
    match aim.kind {
        Kind::Link => {
            let web = aim.href.starts_with("http");
            match order(&aim.label, 2) {
                Some(why) => Risk::Danger(why),
                None if web && local(&aim.href) => visit(&aim.href),
                None if web => Risk::Free,
                None => Risk::Ask,
            }
        }
        Kind::Field | Kind::List => Risk::Free,
        Kind::Check | Kind::File => Risk::Ask,
        _ => {
            let agrees = AGREES.contains(&words(&aim.label).trim());
            let why = deed(&aim.label)
                .or_else(|| deed(&aim.hint))
                .or_else(|| deed(&aim.about).filter(|_| agrees));
            match why {
                Some(why) => Risk::Danger(why),
                None if aim.quiet => Risk::Free,
                None if aim.card => Risk::Danger(CARD),
                None => Risk::Ask,
            }
        }
    }
}

const CARD: &str = "Вместе с этим уйдут данные карты";

// Пробел в конце — слово целиком, без пробела — только его начало.
const DEEDS: [(&str, &[&str]); 4] = [
    (
        "Может списать деньги или оформить заказ",
        &[
            "оплати", "оплате ", "оплату ", "заплатить ", "плачу ", "купить ", "куплю ", "заказать ",
            "заказываю ", "оформить ", "оформлени", "оформляю ", "бронировать ", "забронировать ",
            "перевести ", "пополнить ", "пожертвовать ", "внести ", "pay ", "buy ", "purchase ",
            "checkout ", "check out ", "order now ", "place order ", "place your order ", "book now ",
            "donate ", "transfer ", "subscribe ",
        ],
    ),
    (
        "Удаляет или отменяет то, что потом может не вернуться",
        &[
            "удалить ", "удалите ", "удаляю ", "очистить корзину ", "очистить истори", "отменить заказ",
            "отменить бронь ", "отменить бронирование ", "отменить подписк", "отменить запись ",
            "закрыть счет ", "закрыть аккаунт ", "delete ", "remove ", "erase ", "trash ", "empty recycle bin ",
            "cancel order ", "cancel subscription ", "deactivate ", "close account ",
        ],
    ),
    (
        "Отправит или опубликует это от имени пользователя",
        &[
            "отправить ", "отправляю ", "отправьте ", "опубликовать ", "публиковать ", "запостить ",
            "разместить ", "откликнуться ", "пригласить ", "подать ", "записаться ", "send ", "submit ",
            "publish ", "post ", "tweet ",
        ],
    ),
    (
        "Подтверждает действие, которое может быть необратимым",
        &["подтвердить ", "подтверждаю ", "подтвердите ", "confirm "],
    ),
];

const AGREES: [&str; 12] = [
    "да", "ок", "хорошо", "продолжить", "далее", "готово", "согласен", "принять", "ok", "yes",
    "continue", "accept",
];

pub(super) fn words(text: &str) -> String {
    let mut plain = String::from(" ");
    let mut small = false;
    for c in text.chars() {
        // В названиях классов слова слиты: btnDelete.
        if small && c.is_uppercase() || !c.is_alphanumeric() && !plain.ends_with(' ') {
            plain.push(' ');
        }
        if c.is_alphanumeric() {
            plain.extend(c.to_lowercase().map(|c| if c == 'ё' { 'е' } else { c }));
        }
        small = c.is_lowercase();
    }
    plain + " "
}

fn deed(text: &str) -> Option<&'static str> {
    let text = words(text);
    let has = |all: &[&str]| all.iter().any(|word| text.contains(&format!(" {word}")));
    DEEDS.iter().find(|(_, all)| has(all)).map(|(why, _)| *why)
}

/// Короткая подпись, которая начинается с дела: «Удалить чат», а не «Как удалить чат».
fn order(label: &str, longest: usize) -> Option<&'static str> {
    let text = words(label);
    let count = text.split_whitespace().filter(|word| word.contains(char::is_alphabetic)).count();
    let starts = |all: &[&str]| all.iter().any(|word| text[1..].starts_with(word));
    DEEDS.iter().filter(|_| count <= longest).find(|(_, all)| starts(all)).map(|(why, _)| *why)
}

/// Чем опасно нажать на это в окне программы. Длинные подписи бывают у писем и чатов в списке.
pub fn harm(label: &str) -> Option<&'static str> {
    order(label, 4)
}

/// В Проводнике это сочетание удаляет мимо корзины.
pub fn erases(key: &str) -> bool {
    let key: String = key.to_lowercase().split_whitespace().collect();
    matches!(key.as_str(), "shift+delete" | "shift+del")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::Press;

    fn aim(kind: Kind, label: &str) -> Aim {
        Aim { kind, label: label.into(), site: "tea.ru".into(), ..Aim::default() }
    }

    fn dangerous(risk: Risk) -> bool {
        matches!(risk, Risk::Danger(_))
    }

    #[test]
    fn a_click_that_pays_deletes_or_publishes_is_always_asked() {
        let click = |aim: &Aim| touch(&Action::Click { n: Some(1), label: String::new() }, aim);
        for bad in [
            "Оплатить 1 200 ₽", "Перейти к оплате", "Купить в 1 клик", "Оформить заказ", "Перейти к оформлению",
            "Подтвердить", "УДАЛИТЬ", "Удалить из корзины", "Отменить заказ", "Отправить", "Опубликовать",
            "Откликнуться", "Place your order", "Buy now", "Pay $5", "Send", "Delete account", "Confirm",
        ] {
            assert!(dangerous(click(&aim(Kind::Button, bad))), "{bad}");
        }
        for ask in [
            "В корзину", "Добавить в избранное", "Войти", "Принять", "Показать ещё", "Отмена", "Далее",
            "Заказы", "Отправления", "Add to cart", "Next", "OK", "Удалённая работа",
        ] {
            assert_eq!(click(&aim(Kind::Button, ask)), Risk::Ask, "{ask}");
        }
        let icon = Aim { hint: "btn js-btnDelete".into(), ..aim(Kind::Button, "") };
        assert!(dangerous(click(&icon)));
        let agree = Aim { about: "Удалить аккаунт навсегда?".into(), ..aim(Kind::Button, "Да") };
        assert!(dangerous(click(&agree)));
        assert_eq!(click(&Aim { label: "Нет".into(), ..agree }), Risk::Ask);
        assert_eq!(click(&Aim { quiet: true, ..aim(Kind::Button, "Описание") }), Risk::Free);
        assert!(dangerous(click(&Aim { card: true, ..aim(Kind::Button, "Далее") })));
        assert!(dangerous(click(&aim(Kind::Question, "Вы уверены?"))));
    }

    #[test]
    fn links_are_free_unless_they_do_something() {
        let link = |label: &str, href: &str| {
            touch(&Action::Click { n: Some(1), label: String::new() }, &Aim { href: href.into(), ..aim(Kind::Link, label) })
        };
        for free in ["Корзина", "Оплата и доставка", "Купить чай улун в Москве", "Как удалить аккаунт", "Мои заказы"] {
            assert_eq!(link(free, "https://tea.ru/a"), Risk::Free, "{free}");
        }
        for bad in ["Купить", "Оплатить 100 ₽", "Удалить аккаунт", "Оформить заказ"] {
            assert!(dangerous(link(bad, "https://tea.ru/a")), "{bad}");
        }
        assert!(dangerous(link("Настройки", "http://192.168.0.1/reboot")));
        assert_eq!(link("Написать нам", "mailto:a@tea.ru"), Risk::Ask);
    }

    #[test]
    fn a_button_of_a_program_that_deletes_or_sends_is_noticed() {
        for bad in [
            "Очистить корзину", "Empty Recycle Bin", "Удалить", "Удалить без возможности восстановления", "Delete\tShift+Del",
            "Отправить", "Отправить сообщение", "Send", "Оплатить 100 ₽",
        ] {
            assert!(harm(bad).is_some(), "{bad}");
        }
        for fine in [
            "Корзина", "Сохранить", "Отправленные", "Да", "OK", "Копировать", "Удалённая работа", "",
            "Удалить старые письма до пятницы, 12:30, прочитано",
        ] {
            assert_eq!(harm(fine), None, "{fine}");
        }
        assert!(erases("Shift + Delete") && !erases("delete") && !erases("shift+d"));
    }

    #[test]
    fn typing_is_asked_by_what_it_leads_to() {
        let typed = |enter, aim: &Aim| touch(&Action::Type { n: Some(1), text: "а".into(), enter }, aim);
        let field = aim(Kind::Field, "Имя");
        assert_eq!((typed(false, &field), typed(true, &field)), (Risk::Ask, Risk::Ask));
        assert!(dangerous(typed(false, &Aim { secret: true, ..field.clone() })));
        assert!(dangerous(typed(true, &Aim { many: true, ..field.clone() })));
        assert!(dangerous(typed(true, &Aim { card: true, ..field.clone() })));
        let order = Aim { submit: "Заказать".into(), ..field.clone() };
        assert!(dangerous(typed(true, &order)) && typed(false, &order) == Risk::Ask);
        let search = Aim { search: true, ..field.clone() };
        assert_eq!((typed(false, &search), typed(true, &search)), (Risk::Free, Risk::Free));
        let key = |name: &str, aim: &Aim| touch(&Action::Key(Press::parse(name).unwrap()), aim);
        assert!(dangerous(key("enter", &order)) && dangerous(key("space", &aim(Kind::Button, "Оплатить"))));
        assert_eq!((key("enter", &search), key("ctrl+s", &field)), (Risk::Free, Risk::Ask));
        assert_eq!(touch(&Action::Scroll { up: false }, &field), Risk::Free);
    }

    #[test]
    fn home_addresses_are_always_asked() {
        assert_eq!(visit("https://ozon.ru/"), Risk::Ask);
        assert!(dangerous(visit("http://192.168.1.1/")) && dangerous(visit("http://localhost:3000/")));
    }

    #[test]
    fn plugins_are_read_but_not_changed() {
        let script = crate::paths::plugins().join("pdf").join("files").join("run.py");
        let places = Places::new("", "");
        assert_eq!(places.read(&script), Risk::Free);
        assert!(dangerous(places.write(&script)));
    }

    #[test]
    fn browser_profiles_are_closed() {
        let own = crate::paths::browser();
        assert!(profile(&own) && profile(&own.join("Default/Network/Cookies")));
        let root = crate::paths::root();
        assert!(!profile(root) && !profile(&root.join("Browser2")));
        for bad in [
            r"C:\Users\a\AppData\Local\Microsoft\Edge\User Data",
            "C:/Users/a/AppData/Local/Yandex/YandexBrowser/User Data/Default",
            r"C:\Users\a\AppData\Roaming\Mozilla\Firefox\Profiles\x",
            r"D:\copy\key4.db",
        ] {
            assert!(logins(Path::new(bad)), "{bad}");
        }
        for ok in [r"C:\Program Files\Google\Chrome\Application\chrome.exe", r"D:\Work\User Data\list.txt"] {
            assert!(!logins(Path::new(ok)), "{ok}");
        }
        assert!(holds_secrets(&home()) && holds_secrets(&home().join("AppData/Local/Google")));
        assert!(!holds_secrets(&home().join("Documents")));
    }

    #[test]
    fn the_app_does_not_read_its_own_chats() {
        let data = crate::paths::data();
        assert!(inner(&data) && inner(&data.join("chats/a.json")) && inner(&data.join("Update/previous.exe")));
        assert!(!inner(&data.join("images/a.png")) && !inner(crate::paths::root()));
        let copy = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string()).join("Data");
        std::fs::create_dir_all(copy.join("chats")).unwrap();
        assert!(!inner(&copy.join("chats/1.json")), "просто папка с таким именем");
        std::fs::write(copy.join("settings.json"), "{}").unwrap();
        assert!(inner(&copy.join("chats/1.json")) && inner(&copy.join("undo/1")) && !inner(&copy.join("images/a.png")));
        std::fs::remove_dir_all(copy.parent().unwrap()).unwrap();
        let said = |text: String| invited(&[crate::storage::ChatMessage::new(crate::storage::Role::User, &text)]);
        assert!(said(format!("Посмотри, сколько файлов в {}", data.join("chats").display())));
        assert!(said("Что записано в Data/settings.json?".into()) && !said("Посмотри Documents/data.txt".into()));
        assert!(!said("Разбери data".into()), "просто слово");
    }

    #[test]
    fn personal_folders_are_open_and_secrets_are_not() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(dir.join("work/.ssh")).unwrap();
        std::fs::create_dir_all(dir.join("work2")).unwrap();
        let at = |s: &str| dir.join(s);
        let mut places = Places::new(at("work").to_str().unwrap(), at("Фото").to_str().unwrap());
        places.system.push(dir.join("sys"));
        assert_eq!(places.write(&at("Фото/кот.png")), Risk::Ask);
        assert_eq!(places.read(&at("work/a/b.txt")), Risk::Free);
        assert_eq!(places.read(&at("work2/b.txt")), Risk::Ask);
        for s in ["work/.ssh/config", "work/.env", "work/key.pem", "work/.ENV.local"] {
            assert!(matches!(places.read(&at(s)), Risk::Danger(_)), "{s}");
            assert!(matches!(places.write(&at(s)), Risk::Danger(_)), "{s}");
        }
        assert_eq!(places.write(&at("work/new/file.rs")), Risk::Ask);
        assert!(matches!(places.write(&at("sys/x.dll")), Risk::Danger(_)));
        assert!(matches!(places.write(&at("elsewhere/x")), Risk::Danger(_)));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("work2"), dir.join("work/link")).unwrap();
            assert_eq!(places.read(&at("work/link/b.txt")), Risk::Ask);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
