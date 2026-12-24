use super::{
    Output, files,
    foreign::Deed,
    judge::{self, Opens},
    kinds::{HELPERS, LEARN, PHONE, PLAN, PLANS, POWER, RECALL, SCHEDULE, SKILL, UNDO, WAIT},
    lesson::{self, Lesson},
    policy::{self, Places, Risk},
    recap::Plan,
    shell,
};
use crate::{
    agenda::{self, Step},
    browser::{self, Action, Kind, Press},
    computer::{self, Arrange, Button, DesktopAction, Direction},
    journal::{self, Trail},
    platform,
    plugins::{Skill, own::Recipe},
    storage::{AppSettings, Mode, ToolCall},
    web,
};
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

const LONGEST: u64 = 600;
const USUAL: u64 = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Access {
    pub mode: Mode,
    pub web: bool,
    pub windows: bool,
    pub browser: bool,
    pub phone: bool,
    pub recall: bool,
    pub helpers: usize,
    pub swift: bool,
}

impl Access {
    pub fn of(settings: &AppSettings) -> Self {
        Self {
            mode: settings.mode,
            web: settings.web,
            windows: settings.windows,
            browser: settings.browser,
            phone: settings.phone,
            recall: settings.recall,
            helpers: settings.helpers,
            swift: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Tool {
    Command { command: String, dir: PathBuf, seconds: u64 },
    Read { path: PathBuf, from: usize, lines: usize },
    Write { path: PathBuf, content: String },
    Edit { path: PathBuf, old: String, new: String, all: bool },
    List { path: PathBuf, find: String, text: String },
    Move { from: PathBuf, to: PathBuf },
    Delete { path: PathBuf, forever: bool },
    Undo { task: i64, about: String, files: String },
    Hand { path: PathBuf },
    Remember { note: String },
    Recall { query: String, number: Option<usize> },
    Schedule(Step),
    Open { name: String },
    Show { path: PathBuf },
    Site { url: String },
    Search { query: String },
    Page { url: String, part: usize },
    Play { query: String, latest: bool },
    Helpers { tasks: Vec<String> },
    Skill { name: String },
    Learn(Box<Lesson>),
    Plan(Plan),
    Wait { seconds: u64 },
    Window { name: String, order: Arrange },
    Desktop(DesktopAction),
    Browse(browser::Request),
    Foreign(Deed),
}

fn function(name: &str, about: &str, fields: Value, required: &[&str]) -> Value {
    json!({"type":"function","function":{"name":name,"description":about,
        "parameters":{"type":"object","properties":fields,"required":required}}})
}

pub fn schemas(access: &Access, skills: &[Skill]) -> Vec<Value> {
    let Access { mode, web, windows, browser, phone, recall, helpers, swift } = *access;
    let shared = |about: &str, many: &str| match swift {
        true => format!("{about}. {many} читай через {HELPERS}: так намного быстрее"),
        false => about.to_owned(),
    };
    let s = |about: &str| json!({"type":"string","description":about});
    let n = |about: &str| json!({"type":"integer","description":about});
    let b = |about: &str| json!({"type":"boolean","description":about});
    let int = || json!({"type":"integer"});
    let mut all = vec![function(
        "remember",
        "Запомнить факт о пользователе или его просьбу на будущее. Только важное и надолго",
        json!({"note":s("Один короткий факт")}),
        &["note"],
    )];
    if recall {
        all.push(function(
            RECALL,
            "Найти, о чём пользователь говорил с тобой в прошлых чатах. Возвращает выдержки с датами",
            json!({"query":s("Слова из того разговора: предмет, имя, название"),
                "number":n("Номер найденной записи, чтобы прочитать её целиком")}),
            &["query"],
        ));
    }
    let meanwhile = match mode {
        Mode::Chat => "",
        _ => ". Если загрузку нужно переждать, чтобы продолжить эту же задачу, это wait",
    };
    let forms = "через 10 минут, завтра 18:00, 24.12.2026 09:00, каждый день 09:00, по будням 10:00, \
        каждый пн и ср 19:00, каждый час, после загрузок";
    all.push(function(
        SCHEDULE,
        &format!("Записать на потом то, о чём просит пользователь: напоминание или дело на время, по дням, до события. \
         Просят сказать, когда что-то появится или закончится, а этого ещё нет — запиши сюда проверку. \
         Приложение начнёт само, поэтому не жди и не засыпай в команде{meanwhile}"),
        json!({"what":s("О чём напомнить или что сделать. Полностью: эту переписку ты уже не увидишь"),
            "when":s(&format!("Когда, одним из видов: {forms}. Если ждать события: раз в 5 минут, пока не случится. \
                Время «через …» не пересчитывай")),
            "who":{"type":"string","enum":["user","assistant"],
                "description":"Чьё это дело. user — пользователь сделает его сам, ему нужно только напомнить: \
                    полить цветы, выйти на созвон. assistant — ты сам узнаешь, проверишь или сделаешь и пришлёшь \
                    результат: новости, пришло ли письмо, копия фото"},
            "pc_after":{"type":"string","enum":["shutdown","sleep"],
                "description":"Только если в этой же просьбе велят потом выключить или усыпить компьютер"}}),
        &["what", "when", "who"],
    ));
    all.push(function(
        POWER,
        "Выключить или усыпить этот компьютер, сейчас или потом. Другую технику так не выключить",
        json!({"how":{"type":"string","enum":["shutdown","sleep"]},
            "when":s("Когда, одним из видов: после загрузок (когда приложение докачает модель или плагин), сейчас, \
                через 10 минут, завтра 18:00, 24.12.2026 09:00, каждый день 00:00, по будням 23:00. \
                Время «через …» не пересчитывай")}),
        &["how", "when"],
    ));
    all.push(function(
        PLANS,
        "Что записано на потом: list — показать, remove — убрать одно, met — событие, которого ждали, случилось",
        json!({"do":{"type":"string","enum":["list","remove","met"]},"id":n("Для remove: номер из list")}),
        &["do"],
    ));
    if !skills.is_empty() {
        let names: Vec<_> = skills.iter().map(|skill| &skill.name).collect();
        all.push(function(
            SKILL,
            "Получить инструкцию навыка. Вызови до начала работы, если задача подходит под его описание",
            json!({"name":{"type":"string","enum":names,"description":"Имя навыка"}}),
            &["name"],
        ));
    }
    if web {
        all.extend([
            function(
                "web_search",
                "Найти в интернете. Возвращает адреса страниц и выдержки из них",
                json!({"query":s("Что найти, обычными словами")}),
                &["query"],
            ),
            function(
                "open_page",
                &shared("Прочитать страницу сайта, если выдержек из поиска мало", "Три страницы и больше"),
                json!({"url":s("Адрес из поиска или от пользователя"),
                    "part":n("Номер части длинной страницы, по умолчанию 1")}),
                &["url"],
            ),
        ]);
    }
    if helpers > 0 && (web || mode != Mode::Chat) {
        all.push(function(
            HELPERS,
            if swift {
                "Поручить поиск и чтение быстрой модели. Все файлы и страницы, если их три или больше, \
                 читай только так. Каждый помощник сам ищет и читает, потом возвращает короткий вывод. \
                 Одному можно дать несколько файлов. Они не видят переписку и ничего не меняют"
            } else {
                "Раздать части большой задачи помощникам. Каждый сам ищет и читает, потом возвращает \
                 короткий вывод. Они не видят переписку и ничего не меняют"
            },
            json!({"tasks":{"type":"array","items":{"type":"string"},"minItems":1,"maxItems":helpers,
                "description":"По одному полному заданию на помощника: что узнать, где и что вернуть"}}),
            &["tasks"],
        ));
    }
    if mode == Mode::Chat {
        return all;
    }
    let window = "Если нужно не текущее окно";
    let element = "Номер из последнего показа окна";
    let front = "true, если обычный клик не сработал";
    let shell = if cfg!(windows) { "PowerShell" } else { "sh" };
    let points = |about: &str| {
        json!({"type":"array","items":{"type":"string"},"maxItems":20,"description":about})
    };
    all.extend([
        function(
            PLAN,
            "Записать план и отмечать в нём сделанное. Только для большой задачи, где больше пяти \
             шагов. Присылай список целиком и сразу, в том же ответе, следующее действие",
            json!({"done":points("Что уже сделано"),"left":points("Что осталось, по порядку")}),
            &["left"],
        ),
        function(
            WAIT,
            "Подождать посреди задачи, пока что-то загружается, ставится или запускается, и сразу увидеть, что \
             стало с окном. Вызывай вместо того, чтобы смотреть снова и снова",
            json!({"seconds":n("Сколько ждать: программа открывается — 10, загрузка — 60, до 600")}),
            &["seconds"],
        ),
        function(
            "run_command",
            &format!("Выполнить команду {shell} и получить вывод. Несколько команд разделяй ;. Знака && и команды wmic здесь нет, zip делает Compress-Archive. Здесь же считай: суммы, строки и средние по файлу. Не для окон и не для ожидания ввода"),
            json!({"command":s("Команда"),"dir":s("Папка запуска, по умолчанию рабочая"),
                "timeout":n("Секунд до прерывания, по умолчанию 120")}),
            &["command"],
        ),
        function(
            "read_file",
            &shared(
                "Прочитать текстовый файл, лог или посмотреть картинку. Саму программу для этого запускать не нужно. \
                 Чтобы что-то посчитать, вызови run_command",
                "Три файла и больше",
            ),
            json!({"path":s("Путь"),"from_line":n("С какой строки"),"lines":n("Сколько строк")}),
            &["path"],
        ),
        function(
            "write_file",
            "Создать файл или полностью заменить его содержимое. Нужные папки создаются сами",
            json!({"path":s("Путь"),"content":s("Всё содержимое файла")}),
            &["path", "content"],
        ),
        function(
            "edit_file",
            "Заменить фрагмент в существующем файле. Сначала прочитай файл",
            json!({"path":s("Путь"),"old_text":s("Точный фрагмент из файла"),
                "new_text":s("Чем заменить"),"all":b("Заменить все совпадения")}),
            &["path", "old_text", "new_text"],
        ),
        function(
            "list_files",
            "Узнать, что лежит в папке, или найти файлы во всех вложенных папках по имени или содержимому. \
             На экране ничего не открывает",
            json!({"path":s("Папка"),"find":s("Часть имени или маски через |: отчёт, *.jpg|*.png"),
                "text":s("Текст, который есть внутри файла")}),
            &["path"],
        ),
        function(
            "move_path",
            "Переместить или переименовать файл или папку",
            json!({"from":s("Откуда"),"to":s("Куда")}),
            &["from", "to"],
        ),
        function(
            "delete_path",
            "Удалить файл или папку в корзину. Саму корзину не очищай: в ней есть и чужое",
            json!({"path":s("Путь"),"forever":b("true — мимо корзины. Только если просят удалить безвозвратно")}),
            &["path"],
        ),
        function(
            UNDO,
            "Вернуть файлы, какими они были до прошлой задачи. Вызови, если просят отменить сделанное. \
             Команды и действия в окнах так не отменить",
            json!({}),
            &[],
        ),
    ]);
    all.push(function(
        LEARN,
        "Сохранить навык, чтобы потом делать такую задачу сразу правильно. Вызови, если просят запомнить, \
         как это делать. Удачные вызовы последней задачи приложение допишет само. Навык с тем же именем заменяется",
        json!({"name":s("Название на языке пользователя, 1–3 слова"),
            "when":s("В каких задачах применять, одним предложением"),
            "steps":s("Шаги, что важно и чего избегать. Без паролей и личного")}),
        &["name", "when", "steps"],
    ));
    if phone {
        all.push(function(
            PHONE,
            "Отправить файл с этого компьютера на телефон пользователя. Телефон сам спросит, сохранять ли его",
            json!({"path":s("Путь к файлу")}),
            &["path"],
        ));
    }
    if browser {
        all.push(function(
            "browser",
            "Отдельный браузер помощника, где пользователь вошёл на свои сайты: корзина, почта, кабинеты, формы. \
             Каждое действие само показывает страницу или что на ней изменилось. \
             Найти товар или письмо: type в поле поиска сайта с then_enter, \
             название в начальной форме: «красное платье»",
            json!({"do":{"type":"string",
                    "enum":["look","open","click","type","key","scroll","back","tab"],
                    "description":"look — показать страницу заново, scroll — её следующая часть"},
                "element_index":n("Обязательно для click и type: номер из [скобок] на странице. Для tab — номер вкладки"),
                "text":s("open — адрес, type — что ввести или выбрать, key — клавиша, \
                    look — слово в тексте страницы, scroll — up, чтобы вернуться"),
                "then_enter":b("Для type: true — потом нажать Enter")}),
            &["do"],
        ));
    }
    if windows || browser {
        all.push(function(
            "open_site",
            "Открыть сайт в обычном браузере пользователя. Больше ничего делать не нужно",
            json!({"url":s("Адрес, например https://youtube.com")}),
            &["url"],
        ));
    }
    if web && (windows || browser) {
        all.push(function(
            "play_video",
            "Включить песню, клип или видео с YouTube. Само находит и открывает в обычном браузере \
             пользователя, больше ничего делать не нужно",
            json!({"query":s("Песня, тема или имя автора, как написал пользователь"),
                "latest":b("true, если просят последнее или новое видео автора. Тогда в query только его имя")}),
            &["query"],
        ));
    }
    if !windows {
        return all;
    }
    all.extend([
        function(
            "open_app",
            "Открыть на экране программу, файл или папку. Программа сразу показывает своё окно, и в нём можно печатать. \
             Свернуть или закрыть открытую — это window",
            json!({"name":s("Программа: блокнот, chrome, калькулятор, steam"),
                "path":s("Или путь к файлу или папке: папка откроется в Проводнике, файл в своей программе")}),
            &[],
        ),
        function(
            "window",
            "Свернуть, развернуть на весь экран или закрыть окно. Само находит его по названию, \
             смотреть ничего не нужно",
            json!({"do":{"type":"string","enum":["minimize","maximize","close"]},
                "name":s("Программа или слово из заголовка: chrome, блокнот. all — все окна, current — верхнее")}),
            &["do", "name"],
        ),
        function("list_windows", "Показать открытые окна и их ID", json!({}), &[]),
        function(
            "look",
            "Показать содержимое окна и номера его элементов. Картинка долгая, она нужна, только если важен внешний вид. \
             К игре и другим окнам без элементов она приложится сама. Если там загрузка, вызови wait",
            json!({"window_id":n(window),"find":s("Показать только элементы с этим текстом"),
                "picture":b("true — добавить картинку окна"),"screen":b("true — картинка всего экрана")}),
            &[],
        ),
        function(
            "focus_window",
            "Вывести окно вперёд и показать его содержимое",
            json!({"window_id":n(window)}),
            &["window_id"],
        ),
        function(
            "click",
            "Нажать мышью в окне и показать, что изменилось. Нужен element_index, а если его нет, точка на картинке",
            json!({"window_id":n(window),"element_index":n(element),
                "x":n("Пиксель последней картинки окна"),"y":int(),
                "count":n("2 для двойного клика"),
                "button":{"type":"string","enum":["left","right","middle"]},"foreground":b(front)}),
            &[],
        ),
        function(
            "type_text",
            "Ввести текст и показать, что изменилось. Без element_index печатает там, где стоит курсор. В калькулятор печатай пример целиком: 12*3=",
            json!({"window_id":n(window),"text":s("Текст"),"element_index":n(element),
                "enter":b("true — сразу после текста нажать Enter")}),
            &["text"],
        ),
        function(
            "press_key",
            "Нажать клавишу или сочетание и показать, что изменилось",
            json!({"window_id":n(window),"key":s("Например: enter, ctrl+s, alt+f4")}),
            &["key"],
        ),
        function(
            "scroll",
            "Прокрутить окно",
            json!({"window_id":n(window),"direction":{"type":"string","enum":["up","down","left","right"]},
                "amount":n("Шагов, от 1 до 50"),"element_index":n(element)}),
            &["direction"],
        ),
        function(
            "drag",
            "Перетащить мышью между двумя точками последней картинки окна",
            json!({"window_id":n(window),"from_x":int(),"from_y":int(),"to_x":int(),"to_y":int()}),
            &["from_x", "from_y", "to_x", "to_y"],
        ),
    ]);
    all
}

#[derive(Clone, Copy, Default)]
struct Num(Option<i64>);

impl<'de> Deserialize<'de> for Num {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let n = match &v {
            Value::Null => return Ok(Self(None)),
            Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f.round() as i64)),
            Value::String(s) if s.trim().is_empty() => return Ok(Self(None)),
            Value::String(s) => s.trim_matches(['[', ']', ' ']).parse().ok(),
            _ => None,
        };
        n.map(|n| Self(Some(n))).ok_or_else(|| serde::de::Error::custom("нужно целое число"))
    }
}

impl Num {
    fn get<T: TryFrom<i64>>(self, name: &str) -> Result<Option<T>> {
        self.0
            .map(|n| T::try_from(n).map_err(|_| anyhow!("Недопустимое значение {name}: {n}")))
            .transpose()
    }
    fn need<T: TryFrom<i64>>(self, name: &str) -> Result<T> {
        self.get(name)?.ok_or_else(|| anyhow!("Не хватает поля {name}"))
    }
}

#[derive(Default)]
struct Tasks(Vec<String>);

impl<'de> Deserialize<'de> for Tasks {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut list: Vec<String> = match Value::deserialize(d)? {
            Value::Array(items) => items
                .into_iter()
                .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned))
                .collect(),
            Value::String(text) => match serde_json::from_str(&text) {
                Ok(list) => list,
                Err(_) => text.lines().map(str::to_owned).collect(),
            },
            _ => return Err(serde::de::Error::custom("tasks — это список строк")),
        };
        list.retain(|task| !task.trim().is_empty());
        Ok(Self(list))
    }
}

#[derive(Default)]
struct Steps(String);

impl<'de> Deserialize<'de> for Steps {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Self(match Value::deserialize(d)? {
            Value::String(text) => text,
            Value::Array(items) => {
                let line = |(i, item): (usize, &Value)| match item.as_str() {
                    Some(text) => format!("{}. {text}", i + 1),
                    None => format!("{}. {item}", i + 1),
                };
                items.iter().enumerate().map(line).collect::<Vec<_>>().join("\n")
            }
            _ => return Err(serde::de::Error::custom("steps — это текст")),
        }))
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Args {
    command: String,
    dir: String,
    timeout: Num,
    path: String,
    from_line: Num,
    lines: Num,
    content: Option<String>,
    old_text: String,
    new_text: Option<String>,
    all: bool,
    forever: bool,
    find: String,
    from: String,
    to: String,
    note: String,
    name: String,
    window_id: Num,
    element_index: Num,
    x: Num,
    y: Num,
    count: Num,
    button: Option<Button>,
    foreground: bool,
    #[serde(alias = "then_enter")]
    enter: bool,
    picture: bool,
    screen: bool,
    text: String,
    key: String,
    direction: Option<Direction>,
    amount: Num,
    from_x: Num,
    from_y: Num,
    to_x: Num,
    to_y: Num,
    query: String,
    latest: bool,
    url: String,
    part: Num,
    tasks: Tasks,
    number: Num,
    when: String,
    steps: Steps,
    #[serde(rename = "do")]
    act: String,
    n: Num,
    what: String,
    who: String,
    how: String,
    pc_after: String,
    id: Num,
    seconds: Num,
}

fn planned(a: &Args) -> Result<Step> {
    let words = agenda::Words { what: &a.what, who: &a.who, when: &a.when, then: &a.pc_after };
    Ok(Step::Add(agenda::Order::parse(&words, chrono::Local::now())?))
}

fn plans(a: &Args) -> Result<Step> {
    Ok(match a.act.trim() {
        "list" => Step::List,
        "remove" => Step::Remove(a.id.need("id")?),
        "met" => Step::Met,
        other => bail!("Действия «{other}» нет. Есть list, remove и met"),
    })
}

fn browse(a: Args) -> Result<Action> {
    let n = if a.n.0.is_some() { a.n } else { a.element_index };
    let texts = [&a.text, &a.url, &a.key, &a.find];
    let text = texts.into_iter().find(|text| !text.trim().is_empty()).cloned().unwrap_or_default();
    Ok(match a.act.trim() {
        "look" => Action::Look { find: text },
        "open" => Action::Open { url: browser::address(&text)? },
        "click" => Action::Click { n: n.get("element_index")?, label: text },
        "type" | "select" => Action::Type { n: n.get("element_index")?, text: a.text, enter: a.enter },
        "key" if text.is_empty() && a.enter => Action::Key(Press::parse("enter")?),
        "key" => {
            ensure!(!text.is_empty(), "Не хватает клавиши. Она пишется в text: enter, escape, tab, space, стрелки, pagedown");
            Action::Key(Press::parse(&text)?)
        }
        "scroll" => Action::Scroll { up: ["up", "вверх"].contains(&text.trim()) },
        "back" => Action::Back,
        "tab" => Action::Tab { n: n.get("element_index")? },
        "" => anyhow::bail!("Не хватает поля do"),
        other => anyhow::bail!(
            "Действия {other} нет. Есть look, open, click, type, key, scroll, back и tab"
        ),
    })
}

pub fn parse(call: &ToolCall, workspace: &Path, vision: bool) -> Result<Tool> {
    let raw = if call.arguments.trim().is_empty() { "{}" } else { &call.arguments };
    let a: Args = serde_json::from_str::<Value>(raw).and_then(serde_json::from_value).map_err(|e| anyhow!("Ошибка в аргументах: {e}"))?;
    let path = |s: &str| files::resolve(s, workspace);
    let window = || Ok::<_, anyhow::Error>(a.window_id.get::<u64>("window_id")?.unwrap_or(0));
    let snapshot_id = String::new();
    Ok(match call.name.as_str() {
        "run_command" => Tool::Command {
            dir: if a.dir.trim().is_empty() { workspace.to_owned() } else { path(&a.dir)? },
            seconds: a.timeout.get("timeout")?.unwrap_or(120),
            command: if cfg!(windows) { shell::bare(&a.command).unwrap_or(a.command) } else { a.command },
        },
        "read_file" => Tool::Read {
            path: path(&a.path)?,
            from: a.from_line.get("from_line")?.unwrap_or(1),
            lines: a.lines.get("lines")?.unwrap_or(400),
        },
        "write_file" => Tool::Write {
            path: path(&a.path)?,
            content: a.content.ok_or_else(|| anyhow!("Не хватает поля content"))?,
        },
        "edit_file" => Tool::Edit {
            path: path(&a.path)?,
            old: a.old_text,
            new: a.new_text.ok_or_else(|| anyhow!("Не хватает поля new_text"))?,
            all: a.all,
        },
        "list_files" => Tool::List {
            path: if a.path.trim().is_empty() { workspace.to_owned() } else { path(&a.path)? },
            find: a.find,
            text: a.text,
        },
        "move_path" => Tool::Move { from: path(&a.from)?, to: path(&a.to)? },
        "delete_path" => Tool::Delete { path: path(&a.path)?, forever: a.forever },
        UNDO => Tool::Undo { task: 0, about: String::new(), files: String::new() },
        PHONE => Tool::Hand { path: path(&a.path)? },
        "remember" => Tool::Remember { note: a.note },
        RECALL => {
            let number = a.number.get("number")?;
            ensure!(number.is_some() || !a.query.trim().is_empty(), "Не хватает поля query");
            Tool::Recall { query: a.query, number }
        }
        SCHEDULE => Tool::Schedule(planned(&a)?),
        PLANS => Tool::Schedule(plans(&a)?),
        POWER => Tool::Schedule(Step::Add(agenda::Order::off(&a.how, &a.when, chrono::Local::now())?)),
        "web_search" => {
            anyhow::ensure!(!a.query.trim().is_empty(), "Не хватает поля query");
            Tool::Search { query: a.query }
        }
        "open_page" => {
            web::address(&a.url)?;
            Tool::Page { url: a.url, part: a.part.get("part")?.unwrap_or(1) }
        }
        "open_site" => Tool::Site { url: browser::address(&a.url)? },
        "play_video" => {
            anyhow::ensure!(!a.query.trim().is_empty(), "Не хватает поля query");
            Tool::Play { query: a.query.trim().to_owned(), latest: a.latest }
        }
        HELPERS => {
            anyhow::ensure!(!a.tasks.0.is_empty(), "Не хватает поля tasks");
            Tool::Helpers { tasks: a.tasks.0 }
        }
        SKILL => {
            let name = a.name.trim().trim_start_matches('/');
            anyhow::ensure!(!name.is_empty(), "Не хватает поля name");
            Tool::Skill { name: name.to_owned() }
        }
        LEARN => {
            ensure!(!a.when.trim().is_empty(), "Не хватает поля when");
            ensure!(!a.steps.0.trim().is_empty(), "Не хватает поля steps");
            let recipe = Recipe { about: a.when, text: a.steps.0 };
            Tool::Learn(Box::new(Lesson { name: a.name, recipe, old: None }))
        }
        PLAN => Tool::Plan(Plan::read(raw)?),
        WAIT => Tool::Wait { seconds: a.seconds.get("seconds")?.unwrap_or(USUAL).clamp(1, LONGEST) },
        "open_app" => opening(&a.name, &a.path, workspace)?,
        "window" => Tool::Window {
            order: match a.act.trim() {
                "minimize" => Arrange::Minimize,
                "maximize" => Arrange::Maximize,
                "close" => Arrange::Close,
                other => anyhow::bail!("Действия {other} нет. Есть minimize, maximize и close"),
            },
            name: a.name.trim().to_owned(),
        },
        "list_windows" => Tool::Desktop(DesktopAction::ListWindows),
        "look" => Tool::Desktop(match (window()?, a.find.trim()) {
            (_, _) if a.screen && vision => DesktopAction::Screenshot { window_id: None },
            (_, _) if a.screen => DesktopAction::ListWindows,
            (window_id, query) if !query.is_empty() => {
                DesktopAction::FindElement { window_id, query: query.to_owned() }
            }
            (id, _) if a.picture && vision => DesktopAction::Screenshot { window_id: Some(id) },
            (id, _) => DesktopAction::Inspect { window_id: Some(id) },
        }),
        "focus_window" => {
            Tool::Desktop(DesktopAction::Focus { window_id: a.window_id.need("window_id")? })
        }
        "click" => Tool::Desktop(DesktopAction::Click {
            window_id: window()?,
            snapshot_id,
            element_index: a.element_index.get("element_index")?,
            x: a.x.get("x")?.filter(|_| a.element_index.0.is_none()),
            y: a.y.get("y")?.filter(|_| a.element_index.0.is_none()),
            count: a.count.get("count")?,
            button: a.button,
            foreground: a.foreground,
        }),
        "type_text" => Tool::Desktop(DesktopAction::TypeText {
            window_id: window()?,
            snapshot_id,
            text: a.text,
            element_index: a.element_index.get("element_index")?,
            enter: a.enter,
            foreground: a.foreground,
        }),
        "press_key" => Tool::Desktop(DesktopAction::PressKey {
            window_id: window()?,
            snapshot_id,
            key: a.key,
            foreground: a.foreground,
        }),
        "scroll" => Tool::Desktop(DesktopAction::Scroll {
            window_id: window()?,
            snapshot_id,
            direction: a.direction.ok_or_else(|| anyhow!("Не хватает поля direction"))?,
            amount: a.amount.get("amount")?,
            element_index: a.element_index.get("element_index")?,
            x: None,
            y: None,
            foreground: a.foreground,
        }),
        "drag" => Tool::Desktop(DesktopAction::Drag {
            window_id: window()?,
            snapshot_id,
            from_x: a.from_x.need("from_x")?,
            from_y: a.from_y.need("from_y")?,
            to_x: a.to_x.need("to_x")?,
            to_y: a.to_y.need("to_y")?,
            duration_ms: None,
            foreground: true,
        }),
        "browser" => Tool::Browse(browser::Request { action: browse(a)?, aim: None }),
        other => anyhow::bail!("Нет инструмента {other}"),
    })
}

fn opening(name: &str, aim: &str, workspace: &Path) -> Result<Tool> {
    let (name, aim) = (name.trim(), aim.trim());
    let aim = if aim.is_empty() && name.contains(['\\', '/']) { name } else { aim };
    let app = computer::known(name).and_then(|names| names.first().copied());
    if aim.is_empty() {
        return Ok(match app {
            Some(app) => Tool::Desktop(DesktopAction::Launch { app: app.into() }),
            None => {
                ensure!(!name.is_empty(), "Не хватает поля name или path");
                Tool::Open { name: name.to_owned() }
            }
        });
    }
    let path = files::resolve(aim, workspace)?;
    let quoted = |text: &str| format!("'{}'", platform::quoted(text));
    let start = |command: String| Tool::Command { command, dir: workspace.to_owned(), seconds: 30 };
    Ok(match app.filter(|app| *app != "explorer") {
        _ if judge::runs(&path) => start(format!("Start-Process {}", quoted(&path.display().to_string()))),
        Some(app) => {
            let given = quoted(&format!("\"{}\"", path.display()));
            start(format!("Start-Process {app} {given}"))
        }
        None => Tool::Show { path },
    })
}

fn short(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

impl Tool {
    pub fn command(&self) -> Option<&str> {
        let Self::Command { command, .. } = self else { return None };
        Some(command)
    }

    pub fn pries(&self) -> bool {
        match self {
            Self::Read { path, .. }
            | Self::Write { path, .. }
            | Self::Edit { path, .. }
            | Self::List { path, .. }
            | Self::Hand { path }
            | Self::Show { path }
            | Self::Delete { path, .. } => policy::inner(path),
            Self::Move { from, to } => policy::inner(from) || policy::inner(to),
            Self::Foreign(deed) => deed.pries(),
            _ => false,
        }
    }

    pub fn logins(&self) -> bool {
        let closed = |path: &Path| policy::logins(path) || policy::profile(path);
        match self {
            Self::Read { path, .. }
            | Self::Write { path, .. }
            | Self::Edit { path, .. }
            | Self::List { path, .. }
            | Self::Hand { path }
            | Self::Show { path }
            | Self::Delete { path, .. } => closed(path),
            Self::Move { from, to } => closed(from) || closed(to),
            Self::Foreign(deed) => deed.logins(),
            _ => false,
        }
    }

    pub fn risk(&self, places: &Places) -> Risk {
        match self {
            Self::Command { .. } => Risk::Ask,
            Self::Read { path, .. } | Self::List { path, .. } | Self::Hand { path } | Self::Show { path } => {
                places.read(path)
            }
            Self::Write { path, .. }
                if journal::too_large(path) && places.write(path) == Risk::Ask =>
            {
                Risk::Danger("Файл слишком большой для запасной копии, вернуть его потом не выйдет")
            }
            Self::Undo { .. } => Risk::Ask,
            Self::Learn(_) => {
                Risk::Danger("По этому тексту помощник будет работать и в других чатах. Прочитайте его")
            }
            Self::Delete { path, forever: true } if places.write(path) == Risk::Ask => {
                Risk::Danger("Сотрёт мимо корзины, вернуть потом не выйдет")
            }
            Self::Write { path, .. } | Self::Edit { path, .. } | Self::Delete { path, .. } => {
                places.write(path)
            }
            Self::Move { from, to } => match (places.write(from), places.write(to)) {
                (Risk::Danger(why), _) | (_, Risk::Danger(why)) => Risk::Danger(why),
                _ => Risk::Ask,
            },
            Self::Remember { .. }
            | Self::Recall { .. }
            | Self::Search { .. }
            | Self::Play { .. }
            | Self::Helpers { .. }
            | Self::Plan(_)
            | Self::Wait { .. }
            | Self::Skill { .. } => Risk::Free,
            Self::Schedule(Step::Add(order)) if !order.remind || order.then.is_some() => Risk::Ask,
            Self::Schedule(_) => Risk::Free,
            Self::Window { order: Arrange::Close, .. } => Risk::Ask,
            Self::Window { .. } => Risk::Free,
            Self::Open { .. } | Self::Page { .. } => Risk::Ask,
            Self::Site { url } => policy::visit(url),
            Self::Desktop(DesktopAction::PressKey { key, .. }) if policy::erases(key) => {
                Risk::Danger("Удалит мимо корзины, вернуть потом не выйдет")
            }
            Self::Desktop(action) if action.restricted() => Risk::Ask,
            Self::Desktop(_) => Risk::Free,
            Self::Foreign(deed) => deed.risk(places),
            Self::Browse(request) => match (&request.action, &request.aim) {
                (action, Some(aim)) => policy::touch(action, aim),
                (Action::Open { url }, None) => policy::visit(url),
                _ => Risk::Free,
            },
        }
    }

    pub fn helpers_title(count: usize) -> String {
        format!("Помощники · {count}")
    }

    pub fn title(&self) -> String {
        match self {
            Self::Command { command, .. } => {
                let line = command.split_whitespace().collect::<Vec<_>>().join(" ");
                crate::text::clip(&line, 90)
            }
            Self::Read { path, .. } => format!("Читаю {}", short(path)),
            Self::Write { path, .. } => format!("Записываю {}", short(path)),
            Self::Edit { path, .. } => format!("Меняю {}", short(path)),
            Self::List { path, find, text } => match (find.as_str(), text.as_str()) {
                ("", "") => format!("Смотрю папку {}", short(path)),
                (what, "") | ("", what) => format!("Ищу «{what}» в {}", short(path)),
                (name, text) => format!("Ищу «{text}» в файлах «{name}» в {}", short(path)),
            },
            Self::Move { from, to } => format!("Перемещаю {} → {}", short(from), short(to)),
            Self::Delete { path, forever: false } => format!("Удаляю в корзину {}", short(path)),
            Self::Delete { path, .. } => format!("Удаляю насовсем {}", short(path)),
            Self::Undo { about, .. } => format!("Возвращаю, как было до просьбы «{about}»"),
            Self::Hand { path } => format!("Отправляю на телефон {}", short(path)),
            Self::Remember { note } => format!("Запоминаю: {}", crate::text::clip(note, 80)),
            Self::Recall { query, .. } if query.trim().is_empty() => "Читаю прошлый чат".into(),
            Self::Recall { query, .. } => format!("Ищу в прошлых чатах: {}", crate::text::clip(query, 80)),
            Self::Schedule(step) => match step {
                Step::Add(order) => {
                    let when = order.when(chrono::Local::now());
                    let then = order.power().map(|then| format!(", потом {}", then.text())).unwrap_or_default();
                    format!("Записываю в расписание: {when}, {}{then}", crate::text::clip(&order.what, 80))
                }
                Step::Remove(id) => format!("Убираю из расписания дело {id}"),
                Step::List => "Смотрю расписание".into(),
                Step::Met => "Заканчиваю проверку".into(),
            },
            Self::Open { name } => format!("Открываю {name}"),
            Self::Show { path } => format!("Открываю {}", short(path)),
            Self::Site { url } => format!("Открываю сайт {}", web::site(url)),
            Self::Window { name, order } => {
                let how = match order {
                    Arrange::Minimize => "Сворачиваю",
                    Arrange::Maximize => "Разворачиваю",
                    Arrange::Close => "Закрываю",
                };
                let what = match name.as_str() {
                    "" | "current" => "верхнее окно",
                    "all" => "все окна",
                    name => name,
                };
                format!("{how} {}", crate::text::clip(what, 80))
            }
            Self::Search { query } => format!("Ищу в интернете «{}»", crate::text::clip(query.trim(), 80)),
            Self::Page { url, part: 0 | 1 } => format!("Читаю сайт {}", web::site(url)),
            Self::Page { url, part } => format!("Читаю сайт {}, часть {part}", web::site(url)),
            Self::Play { query, latest } => {
                let what = if *latest { "последнее видео: " } else { "" };
                format!("Включаю {what}{}", crate::text::clip(query, 80))
            }
            Self::Helpers { tasks } => Self::helpers_title(tasks.len()),
            Self::Learn(lesson) => format!("Запоминаю навык «{}»", lesson.name),
            Self::Skill { name } => format!("Подключаю навык {}", crate::text::clip(name, 80)),
            Self::Plan(plan) => plan.title(),
            Self::Wait { seconds } => format!("Жду {}", spell(*seconds)),
            Self::Desktop(action) => window_title(action),
            Self::Browse(request) => page_title(request),
            Self::Foreign(deed) => deed.title(),
        }
    }

    pub fn detail(&self) -> String {
        match self {
            Self::Command { command, dir, .. } => format!("{command}\n\nПапка: {}", dir.display()),
            Self::Write { path, content } => {
                let note = if path.exists() { "\nФайл уже есть и будет заменён целиком." } else { "" };
                format!("{}{note}\n\n{content}", path.display())
            }
            Self::Edit { path, old, new, .. } => {
                format!("{}\n\nБыло:\n{old}\n\nСтанет:\n{new}", path.display())
            }
            Self::Read { path, .. }
            | Self::List { path, .. }
            | Self::Hand { path }
            | Self::Show { path }
            | Self::Delete { path, .. } => path.display().to_string(),
            Self::Move { from, to } => format!("{}\n→ {}", from.display(), to.display()),
            Self::Undo { files, .. } => files.clone(),
            Self::Learn(lesson) => lesson::shown(&lesson.recipe),
            Self::Remember { note } => note.clone(),
            Self::Schedule(Step::Add(order)) => {
                let then = order.power().map(|then| format!("\nПотом {}", then.text())).unwrap_or_default();
                format!("{}\n\nКогда: {}{then}", order.what, order.when(chrono::Local::now()))
            }
            Self::Schedule(_) | Self::Wait { .. } => String::new(),
            Self::Open { name } | Self::Skill { name } | Self::Window { name, .. } => name.clone(),
            Self::Search { query } | Self::Play { query, .. } | Self::Recall { query, .. } => query.clone(),
            Self::Page { url, .. } | Self::Site { url } => url.clone(),
            Self::Helpers { tasks } => tasks.join("\n\n"),
            Self::Plan(plan) => plan.told(),
            Self::Desktop(action) => action.summary(),
            Self::Browse(request) => page_detail(request),
            Self::Foreign(deed) => deed.detail(),
        }
    }

    pub fn run(
        &self,
        memory: &Path,
        vision: bool,
        trail: &Trail,
        cancel: &AtomicBool,
    ) -> Result<Output> {
        match self {
            Self::Read { path, .. } if files::is_image(path) && !vision => {
                anyhow::bail!("Эта модель не видит картинки")
            }
            Self::Read { path, from, lines } => files::read(path, *from, *lines),
            Self::Write { path, content } => files::write(path, content, trail),
            Self::Edit { path, old, new, all } => files::edit(path, old, new, *all, trail),
            Self::List { path, find, text } => files::list(path, find, text, cancel),
            Self::Move { from, to } => files::relocate(from, to, trail),
            Self::Delete { path, forever: true } => files::erase(path, trail),
            Self::Delete { path, .. } => files::delete(path, trail),
            Self::Remember { note } => {
                crate::storage::remember(memory, note)?;
                Ok(Output::done("Записано в память".into()))
            }
            Self::Open { name } => open(name, cancel),
            Self::Show { path } => show(path, cancel),
            Self::Site { url } => {
                webbrowser::open(url).context("Не удалось открыть браузер")?;
                Ok(Output::done("Открыто в обычном браузере пользователя".into()))
            }
            Self::Window { name, order } => {
                let (text, done) = computer::arrange(name, *order, cancel)?;
                Ok(Output { settled: done, ..Output::text(text) })
            }
            Self::Search { query } => web::search(query).map(Output::text),
            Self::Page { url, part } => web::page(url, *part).map(Output::text),
            Self::Play { query, latest } => {
                let video = web::video(query, *latest)?;
                anyhow::ensure!(!cancel.load(Ordering::Acquire), "Остановлено");
                webbrowser::open(&video.url).context("Не удалось открыть браузер")?;
                let title = video.title.replace('[', "(").replace(']', ")");
                Ok(Output::done(format!(
                    "Открыто в браузере пользователя, играть начнёт само: [{title}]({})",
                    video.url
                )))
            }
            Self::Wait { seconds } => Ok(pause(Duration::from_secs(*seconds), cancel)),
            Self::Command { .. }
            | Self::Desktop(_)
            | Self::Browse(_)
            | Self::Foreign(_)
            | Self::Undo { .. }
            | Self::Learn(_)
            | Self::Recall { .. }
            | Self::Hand { .. }
            | Self::Schedule(_)
            | Self::Helpers { .. }
            | Self::Plan(_)
            | Self::Skill { .. } => {
                anyhow::bail!("Это действие выполняет другой модуль")
            }
        }
    }
}

fn spell(seconds: u64) -> String {
    match (seconds / 60, seconds % 60) {
        (0, seconds) => format!("{seconds} с"),
        (minutes, 0) => format!("{minutes} мин"),
        (minutes, seconds) => format!("{minutes} мин {seconds} с"),
    }
}

fn pause(whole: Duration, cancel: &AtomicBool) -> Output {
    let start = Instant::now();
    while start.elapsed() < whole && !cancel.load(Ordering::Acquire) {
        thread::sleep(Duration::from_millis(100).min(whole.saturating_sub(start.elapsed())));
    }
    Output { waited: true, ..Output::text(format!("Прошло {}.", spell(start.elapsed().as_secs()))) }
}

fn open(name: &str, cancel: &AtomicBool) -> Result<Output> {
    if !cfg!(windows) {
        anyhow::bail!("Открывать программы можно только в Windows")
    }
    let quoted = platform::quoted(name);
    let script = format!(
        "$n='{quoted}'\n$a=@(Get-StartApps | Where-Object {{ $_.Name.IndexOf($n,[StringComparison]::OrdinalIgnoreCase) -ge 0 }} | Sort-Object {{ $_.Name.Length }})\n\
         if(!$a){{ Write-Output \"Программа не найдена в меню Пуск\"; cmd /c exit 1 }} else {{ Start-Process ('shell:AppsFolder\\'+$a[0].AppID); Write-Output ('Открыта: '+$a[0].Name) }}"
    );
    let how = shell::How { opens: Opens::Window, ..shell::How::default() };
    shell::run(&script, &crate::paths::home(), 30, cancel, &how)
}

fn show(path: &Path, cancel: &AtomicBool) -> Result<Output> {
    ensure!(path.exists(), files::absent("Нет", path));
    platform::show(path)?;
    let name = if path.is_dir() { path.file_name() } else { path.file_stem() };
    let name = name.map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned());
    Ok(match computer::appeared(name.trim_end_matches(['\\', '/']), cancel)? {
        Some(title) => Output::done(format!("Открыто у пользователя на экране, окно «{title}»")),
        None => Output::text(format!(
            "Windows открывает {}, но окна с таким названием пока нет. Посмотри list_windows",
            path.display()
        )),
    })
}

fn window_title(action: &DesktopAction) -> String {
    use DesktopAction::*;
    match action {
        Displays | Screenshot { window_id: None } => "Смотрю на экран".into(),
        ListWindows => "Смотрю список окон".into(),
        Inspect { .. } | Screenshot { .. } => "Смотрю на окно".into(),
        FindElement { query, .. } => format!("Ищу в окне «{}»", crate::text::clip(query, 60)),
        FindApplication { query } => format!("Ищу программу {query}"),
        VerifyElement { .. } => "Проверяю окно".into(),
        Launch { app } => format!("Открываю {app}"),
        Focus { .. } => "Открываю окно".into(),
        SetWindowFrame { .. } => "Двигаю окно".into(),
        Click { count: Some(2), .. } => "Двойной клик".into(),
        Click { button: Some(Button::Right), .. } => "Клик правой кнопкой".into(),
        Click { .. } => "Клик".into(),
        TypeText { text, enter, .. } => {
            let end = if *enter { " и Enter" } else { "" };
            format!("Ввожу «{}»{end}", crate::text::clip(text, 60))
        }
        PressKey { key, .. } | HoldKey { key, .. } => format!("Нажимаю {key}"),
        Scroll { .. } => "Прокручиваю".into(),
        MoveCursor { .. } => "Двигаю указатель".into(),
        Drag { .. } => "Перетаскиваю".into(),
    }
}

fn page_title(request: &browser::Request) -> String {
    use crate::text::clip;
    let aim = request.aim.as_deref();
    let label = |n: Option<u32>| match (aim.filter(|aim| !aim.label.is_empty()), n) {
        (Some(aim), _) => format!("«{}»", clip(&aim.label, 60)),
        (None, Some(n)) => format!("[{n}]"),
        (None, None) => "поле".into(),
    };
    match &request.action {
        Action::Look { find } if find.trim().is_empty() => "Смотрю на страницу".into(),
        Action::Look { find } => format!("Ищу на странице «{}»", clip(find.trim(), 60)),
        Action::Open { url } => format!("Открываю в браузере {}", web::site(url)),
        Action::Click { n: None, label } if aim.is_none() => format!("Нажимаю «{}»", clip(label, 60)),
        Action::Click { n, .. } => format!("Нажимаю {}", label(*n)),
        Action::Type { n, text, enter } => {
            let does = if aim.is_some_and(|aim| aim.kind == Kind::List) { "Выбираю" } else { "Ввожу" };
            let hidden = aim.is_none_or(|aim| aim.secret);
            let text = if hidden { "•••".into() } else { clip(text, 60) };
            let end = if *enter { " и Enter" } else { "" };
            format!("{does} «{text}» в {}{end}", label(*n))
        }
        Action::Key(press) => format!("Нажимаю {}", press.name),
        Action::Scroll { .. } => "Листаю страницу".into(),
        Action::Back => "Возвращаюсь назад".into(),
        Action::Tab { n: None } => "Смотрю на вкладки".into(),
        Action::Tab { n: Some(n) } => format!("Перехожу на вкладку {n}"),
    }
}

fn page_detail(request: &browser::Request) -> String {
    let Some(aim) = &request.aim else {
        return match &request.action {
            Action::Open { url } => url.clone(),
            _ => String::new(),
        };
    };
    let mut lines = vec![format!("Сайт {}", aim.site)];
    if let Action::Type { text, .. } = &request.action
        && !aim.secret
    {
        lines.push(format!("Текст: {text}"));
    }
    for (what, text) in [
        ("Элемент", if aim.label.is_empty() { &aim.hint } else { &aim.label }),
        ("Окошко на странице", &aim.about),
        ("Адрес ссылки", &aim.href),
        ("Кнопка формы", &aim.submit),
    ] {
        if !text.is_empty() {
            lines.push(format!("{what}: {text}"));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, args: Value) -> ToolCall {
        ToolCall { id: "1".into(), name: name.into(), arguments: args.to_string() }
    }
    fn get(name: &str, args: Value) -> Result<Tool> {
        parse(&call(name, args), &std::env::temp_dir(), true)
    }

    fn access(mode: Mode, web: bool) -> Access {
        Access { mode, web, windows: true, browser: true, phone: true, recall: false, helpers: 3, swift: false }
    }

    #[test]
    fn every_described_tool_can_be_called() {
        let skills = [Skill {
            name: "pdf".into(),
            about: String::new(),
            path: PathBuf::new(),
            on: true,
        }];
        for schema in schemas(&Access { recall: true, ..access(Mode::Auto, true) }, &skills) {
            let f = &schema["function"];
            let name = f["name"].as_str().unwrap();
            assert_eq!(super::super::kinds::of(name).name, name, "нет в kinds.rs");
            let mut args = json!({});
            for key in f["parameters"]["required"].as_array().unwrap() {
                let field = &f["parameters"]["properties"][key.as_str().unwrap()];
                args[key.as_str().unwrap()] = match field["type"].as_str().unwrap() {
                    "integer" => json!(3),
                    "array" => json!(["задание"]),
                    _ if field["enum"].is_array() => field["enum"][0].clone(),
                    _ if key == "url" => json!("https://example.com"),
                    _ => json!("текст"),
                };
            }
            if name == "open_app" {
                assert!(get(name, args.clone()).is_err());
                args["name"] = json!("текст");
            }
            if [SCHEDULE, POWER].contains(&name) {
                assert!(get(name, args.clone()).is_err(), "время непонятно");
                args["when"] = json!("через 5 минут");
            }
            get(name, args).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        let count = |access: Access| schemas(&access, &[]).len();
        assert_eq!(schemas(&access(Mode::Chat, false), &skills).len(), 5);
        assert_eq!((count(access(Mode::Chat, false)), count(access(Mode::Chat, true))), (4, 7));
        let whole = access(Mode::Ask, true);
        assert_eq!(count(Access { helpers: 0, ..whole }) + 1, count(whole));
        assert!(count(Access { windows: false, ..whole }) < count(whole) - 5);
        assert_eq!(count(Access { browser: false, ..whole }) + 1, count(whole));
        assert_eq!(count(Access { phone: false, ..whole }) + 1, count(whole));
        assert_eq!(count(Access { recall: true, ..access(Mode::Chat, false) }), 5, "вспоминать можно и в разговоре");
    }

    #[test]
    fn tasks_for_helpers_come_in_any_shape() {
        let tasks = |v: Value| match get(HELPERS, json!({"tasks":v})) {
            Ok(Tool::Helpers { tasks }) => tasks,
            other => panic!("{other:?}"),
        };
        assert_eq!(tasks(json!(["а", " ", "б"])), ["а", "б"]);
        assert_eq!(tasks(json!("[\"а\",\"б\"]")), ["а", "б"]);
        assert_eq!(tasks(json!("а\n\nб")), ["а", "б"]);
        assert!(get(HELPERS, json!({"tasks":[]})).is_err());
        assert!(get(HELPERS, json!({"tasks":5})).is_err());
    }

    #[test]
    fn tolerates_strings_but_not_nonsense() {
        let tool = get("click", json!({"window_id":"42","element_index":7,"x":1,"y":2})).unwrap();
        let Tool::Desktop(DesktopAction::Click { window_id, element_index, x, .. }) = tool else {
            panic!()
        };
        assert_eq!((window_id, element_index, x), (42, Some(7), None));
        let Tool::Desktop(mut enter) = get("press_key", json!({"key":"enter"})).unwrap() else {
            panic!()
        };
        assert!(enter.clone().aim(None).is_err());
        enter.aim(Some(9)).unwrap();
        assert_eq!(enter.keyboard(), Some(9));
        assert!(get("focus_window", json!({})).is_err());
        assert_eq!(get("open_site", json!({"url":"ozon.ru"})).unwrap(), Tool::Site { url: "https://ozon.ru/".into() });
        assert!(get("open_site", json!({"url":"file:///C:/a.exe"})).is_err());
        assert!(get("window", json!({"name":"chrome"})).is_err());
        assert!(get("click", json!({"window_id":-1})).is_err());
        assert!(get("click", json!({"window_id":"окно"})).is_err());
        assert!(get("write_file", json!({"path":"a"})).is_err());
        assert!(get("format_disk", json!({})).is_err());
        assert!(get("open_page", json!({"url":"file:///etc/passwd"})).is_err());
        assert!(get("web_search", json!({"query":" "})).is_err());
        assert!(get("use_skill", json!({"name":"/"})).is_err());
        let broken = ToolCall { arguments: "{\"path\":".into(), ..call("read_file", json!({})) };
        assert!(parse(&broken, &std::env::temp_dir(), true).is_err());
    }

    #[test]
    fn things_for_later_are_written_down() {
        let made = |name: &str, args: Value| match get(name, args) {
            Ok(Tool::Schedule(Step::Add(order))) => order,
            other => panic!("{other:?}"),
        };
        let tea = made(SCHEDULE, json!({"what":"чай","when":"через 5 минут","who":"user"}));
        assert!(tea.remind && tea.then.is_none());
        assert_eq!(Tool::Schedule(Step::Add(tea)).risk(&Places::new("", "")), Risk::Free);
        let news = made(SCHEDULE, json!({"what":"новости","when":"каждый день 09:00","who":"assistant"}));
        assert!(!news.remind);

        let wait = json!({"what":"скачалась ли игра","when":"раз в 5 минут, пока не скачается","who":"assistant","pc_after":"shutdown"});
        let game = Tool::Schedule(Step::Add(made(SCHEDULE, wait)));
        assert!(game.title().ends_with("скачалась ли игра, потом выключить компьютер"), "{}", game.title());
        assert_eq!(game.risk(&Places::new("", "")), Risk::Ask);
        let off = Tool::Schedule(Step::Add(made(POWER, json!({"how":"shutdown","when":"через час"}))));
        assert_eq!(off.title().matches("выключить").count(), 1, "{}", off.title());
        assert_eq!(off.risk(&Places::new("", "")), Risk::Ask);

        assert_eq!(get(PLANS, json!({"do":"met"})).unwrap(), Tool::Schedule(Step::Met));
        assert_eq!(get(PLANS, json!({"do":"remove","id":2})).unwrap(), Tool::Schedule(Step::Remove(2)));
        let wrong = get(PLANS, json!({"do":"buy"})).unwrap_err();
        assert!(wrong.to_string().contains("Есть list, remove"), "{wrong}");
    }

    #[test]
    fn a_file_or_a_folder_is_opened_by_the_same_tool() {
        let open = |args: Value| get("open_app", args);
        let at = |name: &str| files::resolve(name, &std::env::temp_dir()).unwrap();
        let shown = |name: &str| Ok::<_, String>(Tool::Show { path: at(name) });
        let said = |args: Value| open(args).map_err(|e| e.to_string());
        assert_eq!(said(json!({"path":"Отчёты"})), shown("Отчёты"));
        assert_eq!(said(json!({"name":"проводник","path":"Отчёты"})), shown("Отчёты"));
        assert_eq!(said(json!({"name":"Отчёты/декабрь.txt"})), shown("Отчёты/декабрь.txt"));
        assert_eq!(said(json!({"name":"декабрь","path":"декабрь.docx"})), shown("декабрь.docx"));
        assert_eq!(said(json!({"name":"steam"})), Ok(Tool::Open { name: "steam".into() }));
        assert!(matches!(open(json!({"name":"Проводник"})), Ok(Tool::Desktop(DesktopAction::Launch { app })) if app == "explorer"));
        assert!(open(json!({})).unwrap_err().to_string().contains("name или path"));

        let command = |args: Value| match open(args) {
            Ok(Tool::Command { command, .. }) => command,
            other => panic!("{other:?}"),
        };
        let own = at("it's.txt").display().to_string().replace('\'', "''");
        assert_eq!(command(json!({"name":"блокнот","path":"it's.txt"})), format!("Start-Process notepad '\"{own}\"'"));
        assert_eq!(command(json!({"path":"Игра.LNK"})), format!("Start-Process '{}'", at("Игра.LNK").display()));
    }

    #[test]
    fn a_video_is_played_by_one_call() {
        let play = |args: Value| get("play_video", args);
        let song = Tool::Play { query: "кино группа крови".into(), latest: false };
        assert_eq!(play(json!({"query":" кино группа крови "})).unwrap(), song);
        let last = play(json!({"query":"Куплинов","latest":true})).unwrap();
        assert_eq!(last.title(), "Включаю последнее видео: Куплинов");
        assert_eq!(last.risk(&Places::new("", "")), Risk::Free);
        assert!(play(json!({"query":""})).is_err());
        let offered = |web, windows, browser| {
            let access = Access { web, windows, browser, ..access(Mode::Ask, web) };
            schemas(&access, &[]).iter().any(|tool| tool["function"]["name"] == "play_video")
        };
        assert!(offered(true, true, false) && offered(true, false, true));
        assert!(!offered(false, true, true) && !offered(true, false, false));
    }

    #[test]
    fn the_browser_is_driven_by_one_tool() {
        let act = |args: Value| match get("browser", args) {
            Ok(Tool::Browse(request)) => Ok(request.action),
            Ok(other) => panic!("{other:?}"),
            Err(e) => Err(e.to_string()),
        };
        assert_eq!(act(json!({"do":"open","text":"ozon.ru"})), Ok(Action::Open { url: "https://ozon.ru/".into() }));
        assert_eq!(act(json!({"do":"open","url":"https://a.ru/x"})), Ok(Action::Open { url: "https://a.ru/x".into() }));
        let click = |n, label: &str| Ok(Action::Click { n, label: label.into() });
        assert_eq!(act(json!({"do":"click","n":"[12]"})), click(Some(12), ""));
        assert_eq!(act(json!({"do":"click","element_index":3})), click(Some(3), ""));
        assert_eq!(act(json!({"do":"click","text":"Найти"})), click(None, "Найти"));
        let twice = ToolCall {
            id: String::new(),
            name: "browser".into(),
            arguments: r#"{"do":"click","element_index":3,"element_index":3}"#.into(),
        };
        assert!(parse(&twice, Path::new("."), false).is_ok());
        let typed = Action::Type { n: Some(4), text: " чай".into(), enter: true };
        assert_eq!(act(json!({"do":"type","n":4,"text":" чай","then_enter":true})), Ok(typed));
        assert!(act(json!({"do":"select","n":4,"text":"Красный"})).unwrap().touches());
        assert_eq!(act(json!({"do":"scroll","text":"up"})), Ok(Action::Scroll { up: true }));
        assert_eq!(act(json!({"do":"tab"})), Ok(Action::Tab { n: None }));
        let enter = act(json!({"do":"key","element_index":7,"then_enter":true}));
        assert_eq!(enter, act(json!({"do":"key","text":"enter"})));
        for (args, why) in [
            (json!({}), "do"),
            (json!({"do":"click","n":-2}), "-2"),
            (json!({"do":"buy"}), "Есть look"),
            (json!({"do":"key","text":"купить"}), "клавиша"),
            (json!({"do":"key","element_index":7}), "пишется в text"),
            (json!({"do":"open","text":"file:///C:/a.txt"}), "read_file"),
            (json!({"do":"open"}), "полный адрес"),
        ] {
            let error = act(args.clone()).unwrap_err();
            assert!(error.contains(why), "{args}: {error}");
        }
    }

    #[test]
    fn a_question_about_a_page_says_what_will_happen() {
        let aim = browser::Aim {
            kind: Kind::Field,
            site: "tea.ru".into(),
            label: "Телефон".into(),
            submit: "Заказать".into(),
            ..browser::Aim::default()
        };
        let action = Action::Type { n: Some(4), text: "+7 900".into(), enter: true };
        let ask = |aim: Option<browser::Aim>| {
            Tool::Browse(browser::Request { action: action.clone(), aim: aim.map(Box::new) })
        };
        assert_eq!(ask(None).title(), "Ввожу «•••» в [4] и Enter");
        assert_eq!(ask(Some(aim.clone())).title(), "Ввожу «+7 900» в «Телефон» и Enter");
        let detail = "Сайт tea.ru\nТекст: +7 900\nЭлемент: Телефон\nКнопка формы: Заказать";
        assert_eq!(ask(Some(aim.clone())).detail(), detail);
        let secret = ask(Some(browser::Aim { secret: true, ..aim }));
        assert!(!secret.title().contains("900") && !secret.detail().contains("900"));
        let open = get("browser", json!({"do":"open","text":"http://192.168.0.1/"})).unwrap();
        assert!(matches!(open.risk(&Places::new("", "")), Risk::Danger(_)));
        assert_eq!(open.detail(), "http://192.168.0.1/");
    }

    #[test]
    fn looking_depends_on_vision() {
        let look = |args: Value, vision| parse(&call("look", args), Path::new("/"), vision).unwrap();
        let whole = json!({"screen":true});
        let picture = json!({"window_id":5,"picture":true});
        assert_eq!(
            look(whole.clone(), true),
            Tool::Desktop(DesktopAction::Screenshot { window_id: None })
        );
        assert_eq!(look(whole, false), Tool::Desktop(DesktopAction::ListWindows));
        assert_eq!(
            look(picture.clone(), true),
            Tool::Desktop(DesktopAction::Screenshot { window_id: Some(5) })
        );
        assert_eq!(
            look(picture, false),
            Tool::Desktop(DesktopAction::Inspect { window_id: Some(5) })
        );
        assert_eq!(
            look(json!({}), true),
            Tool::Desktop(DesktopAction::Inspect { window_id: Some(0) })
        );
    }

    #[test]
    fn risk_levels() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        let places = Places::new(dir.to_str().unwrap(), "");
        let risk = |name: &str, args: Value| {
            parse(&call(name, args), &places.workspace, true).unwrap().risk(&places)
        };
        assert_eq!(risk("read_file", json!({"path":"a.txt"})), Risk::Free);
        assert_eq!(risk("write_file", json!({"path":"a.txt","content":""})), Risk::Ask);
        assert_eq!(risk("delete_path", json!({"path":"a.txt"})), Risk::Ask);
        assert!(matches!(risk("delete_path", json!({"path":"a.txt","forever":true})), Risk::Danger(why) if why.contains("мимо корзины")));
        assert_eq!(risk("look", json!({"window_id":1})), Risk::Free);
        assert_eq!(risk("web_search", json!({"query":"погода"})), Risk::Free);
        assert_eq!(risk("use_skill", json!({"name":"pdf"})), Risk::Free);
        assert_eq!(risk("open_page", json!({"url":"example.com"})), Risk::Ask);
        assert_eq!(risk("open_site", json!({"url":"example.com"})), Risk::Ask);
        assert!(matches!(risk("open_site", json!({"url":"http://192.168.0.1"})), Risk::Danger(_)));
        assert_eq!(risk("open_app", json!({"name":"Блокнот"})), Risk::Free);
        assert_eq!(risk("open_app", json!({"name":"steam"})), Risk::Ask);
        assert_eq!(risk("open_app", json!({"path":"Отчёты"})), Risk::Free);
        assert!(matches!(risk("open_app", json!({"path":".ssh/id_rsa"})), Risk::Danger(_)));
        assert_eq!(risk("open_app", json!({"path":"игра.exe"})), Risk::Ask, "дальше решает судья");
        assert_eq!(risk("click", json!({"window_id":1,"x":1,"y":1})), Risk::Ask);
        assert_eq!(risk("window", json!({"do":"minimize","name":"chrome"})), Risk::Free);
        assert_eq!(risk("window", json!({"do":"close","name":"chrome"})), Risk::Ask);
        assert!(matches!(risk("move_path", json!({"from":"a","to":"~/.ssh/a"})), Risk::Danger(_)));
        std::fs::remove_dir(dir).unwrap();
    }
}
