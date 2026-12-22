use super::{
    Output, files,
    policy::{self, Places, Risk},
    shell,
};
use crate::{
    computer::{Button, DesktopAction, Direction},
    plugins::Skill,
    storage::{AppSettings, Mode, ToolCall},
    web,
};
use anyhow::{Result, anyhow};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Access {
    pub mode: Mode,
    pub web: bool,
    pub windows: bool,
    pub helpers: usize,
}

impl Access {
    pub fn of(settings: &AppSettings) -> Self {
        Self {
            mode: settings.mode,
            web: settings.web,
            windows: settings.windows,
            helpers: settings.helpers,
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
    Delete { path: PathBuf },
    Remember { note: String },
    Open { name: String },
    Search { query: String },
    Page { url: String, part: usize },
    Helpers { tasks: Vec<String> },
    Skill { name: String },
    Desktop(DesktopAction),
}

pub const HELPERS: &str = "ask_helpers";
pub const SKILL: &str = "use_skill";
pub const INPUTS: [&str; 5] = ["click", "type_text", "press_key", "scroll", "drag"];

fn function(name: &str, about: &str, fields: Value, required: &[&str]) -> Value {
    json!({"type":"function","function":{"name":name,"description":about,
        "parameters":{"type":"object","properties":fields,"required":required}}})
}

pub fn schemas(access: &Access, skills: &[Skill]) -> Vec<Value> {
    let Access { mode, web, windows, helpers } = *access;
    let s = |about: &str| json!({"type":"string","description":about});
    let n = |about: &str| json!({"type":"integer","description":about});
    let b = |about: &str| json!({"type":"boolean","description":about});
    let mut all = vec![function(
        "remember",
        "Запомнить факт о пользователе или его просьбу на будущее. Только важное и надолго",
        json!({"note":s("Один короткий факт")}),
        &["note"],
    )];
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
                "Прочитать страницу сайта, если выдержек из поиска мало",
                json!({"url":s("Адрес из поиска или от пользователя"),
                    "part":n("Номер части длинной страницы, по умолчанию 1")}),
                &["url"],
            ),
        ]);
    }
    if helpers > 0 && (web || mode != Mode::Chat) {
        all.push(function(
            HELPERS,
            "Раздать части большой задачи помощникам. Каждый сам ищет и читает, потом возвращает \
             короткий вывод. Они не видят переписку и ничего не меняют",
            json!({"tasks":{"type":"array","items":{"type":"string"},"minItems":1,"maxItems":helpers,
                "description":"По одному полному заданию на помощника: что узнать, где и что вернуть"}}),
            &["tasks"],
        ));
    }
    if mode == Mode::Chat {
        return all;
    }
    let window = "window_id. Если не указан, берётся текущее окно";
    let element = "Номер элемента из последнего показа окна. Надёжнее координат";
    let front = "true, только если обычный клик не сработал";
    let shell = if cfg!(windows) { "PowerShell" } else { "sh" };
    all.extend([
        function(
            "run_command",
            &format!("Выполнить команду {shell} и получить вывод. Не для окон и не для ожидания ввода"),
            json!({"command":s("Команда"),"dir":s("Папка запуска, по умолчанию рабочая"),
                "timeout":n("Секунд до прерывания, по умолчанию 120")}),
            &["command"],
        ),
        function(
            "read_file",
            "Прочитать текстовый файл или посмотреть картинку",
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
            "Показать папку или найти файлы во всех вложенных папках по имени или содержимому",
            json!({"path":s("Папка"),"find":s("Часть имени для поиска"),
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
            "Отправить файл или папку в корзину",
            json!({"path":s("Путь")}),
            &["path"],
        ),
    ]);
    if !windows {
        return all;
    }
    all.extend([
        function(
            "open_app",
            "Открыть программу и показать её окно. Дальше можно сразу печатать",
            json!({"name":s("Например: блокнот, chrome, калькулятор, steam")}),
            &["name"],
        ),
        function("list_windows", "Показать открытые окна и их ID", json!({}), &[]),
        function(
            "look",
            "Показать содержимое окна и номера его элементов. Картинка долгая, она нужна, только если важен внешний вид",
            json!({"window_id":n(window),"find":s("Показать только элементы с этим текстом"),
                "picture":b("true — добавить картинку окна"),"screen":b("true — картинка всего экрана")}),
            &[],
        ),
        function(
            "focus_window",
            "Развернуть окно и вывести вперёд",
            json!({"window_id":n(window)}),
            &["window_id"],
        ),
        function(
            "click",
            "Нажать мышью в окне и показать, что изменилось. Нужен element_index или точка x, y",
            json!({"window_id":n(window),"element_index":n(element),
                "x":n("Пиксель последней картинки окна"),"y":n("Пиксель последней картинки окна"),
                "count":n("2 для двойного клика"),
                "button":{"type":"string","enum":["left","right","middle"]},"foreground":b(front)}),
            &[],
        ),
        function(
            "type_text",
            "Ввести текст и показать, что изменилось. Без element_index печатает там, где стоит курсор",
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
            json!({"window_id":n(window),"from_x":n("x"),"from_y":n("y"),"to_x":n("x"),"to_y":n("y")}),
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
            Value::String(s) => s.trim().parse().ok(),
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
    url: String,
    part: Num,
    tasks: Tasks,
}

fn known_app(name: &str) -> Option<&'static str> {
    let name = name.trim().to_lowercase();
    Some(match name.trim_end_matches(".exe") {
        "notepad" | "блокнот" => "notepad",
        "explorer" | "проводник" => "explorer",
        "excel" | "microsoft excel" => "excel",
        "word" | "winword" | "microsoft word" => "word",
        "calc" | "calculator" | "калькулятор" => "calc",
        "paint" | "mspaint" => "paint",
        "settings" | "параметры" | "настройки" => "settings",
        "edge" | "msedge" | "microsoft edge" => "edge",
        "chrome" | "google chrome" | "хром" => "chrome",
        "firefox" | "mozilla firefox" => "firefox",
        "zen" | "zen browser" => "zen",
        "libreoffice calc" | "libreoffice_calc" => "libreoffice_calc",
        "libreoffice writer" | "libreoffice_writer" => "libreoffice_writer",
        _ => return None,
    })
}

pub fn parse(call: &ToolCall, workspace: &Path, vision: bool) -> Result<Tool> {
    let raw = if call.arguments.trim().is_empty() { "{}" } else { &call.arguments };
    let a: Args = serde_json::from_str(raw).map_err(|e| anyhow!("Ошибка в аргументах: {e}"))?;
    let path = |s: &str| files::resolve(s, workspace);
    let window = || Ok::<_, anyhow::Error>(a.window_id.get::<u64>("window_id")?.unwrap_or(0));
    let snapshot_id = String::new();
    Ok(match call.name.as_str() {
        "run_command" => Tool::Command {
            dir: if a.dir.trim().is_empty() { workspace.to_owned() } else { path(&a.dir)? },
            seconds: a.timeout.get("timeout")?.unwrap_or(120),
            command: a.command,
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
        "delete_path" => Tool::Delete { path: path(&a.path)? },
        "remember" => Tool::Remember { note: a.note },
        "web_search" => {
            anyhow::ensure!(!a.query.trim().is_empty(), "Не хватает поля query");
            Tool::Search { query: a.query }
        }
        "open_page" => {
            web::address(&a.url)?;
            Tool::Page { url: a.url, part: a.part.get("part")?.unwrap_or(1) }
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
        "open_app" => match known_app(&a.name) {
            Some(app) => Tool::Desktop(DesktopAction::Launch { app: app.into() }),
            None => {
                anyhow::ensure!(!a.name.trim().is_empty(), "Не хватает поля name");
                Tool::Open { name: a.name.trim().to_owned() }
            }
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
        other => anyhow::bail!("Нет инструмента {other}"),
    })
}

fn short(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

impl Tool {
    pub fn pries(&self) -> bool {
        match self {
            Self::Command { command, dir, .. } => policy::pries(command, dir) || policy::inner(dir),
            Self::Read { path, .. }
            | Self::Write { path, .. }
            | Self::Edit { path, .. }
            | Self::List { path, .. }
            | Self::Delete { path } => policy::inner(path),
            Self::Move { from, to } => policy::inner(from) || policy::inner(to),
            _ => false,
        }
    }

    pub fn logins(&self) -> bool {
        let closed = |path: &Path| policy::logins(&path.to_string_lossy());
        match self {
            Self::Command { command, dir, .. } => policy::logins(command) || closed(dir),
            Self::Read { path, .. }
            | Self::Write { path, .. }
            | Self::Edit { path, .. }
            | Self::List { path, .. }
            | Self::Delete { path } => closed(path),
            Self::Move { from, to } => closed(from) || closed(to),
            _ => false,
        }
    }

    pub fn risk(&self, places: &Places) -> Risk {
        match self {
            Self::Command { command, dir, .. } if policy::foreign(command, dir) => {
                Risk::Danger("Запускает код из плагина")
            }
            Self::Command { command, .. } => policy::command(command),
            Self::Read { path, .. } | Self::List { path, .. } => places.read(path),
            Self::Write { path, .. } | Self::Edit { path, .. } | Self::Delete { path } => {
                places.write(path)
            }
            Self::Move { from, to } => match (places.write(from), places.write(to)) {
                (Risk::Danger(why), _) | (_, Risk::Danger(why)) => Risk::Danger(why),
                _ => Risk::Ask,
            },
            Self::Remember { .. }
            | Self::Search { .. }
            | Self::Helpers { .. }
            | Self::Skill { .. } => Risk::Free,
            Self::Open { .. } | Self::Page { .. } => Risk::Ask,
            Self::Desktop(action) if action.needs_confirmation() || action.advanced() => Risk::Ask,
            Self::Desktop(_) => Risk::Free,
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
            Self::Delete { path } => format!("Удаляю в корзину {}", short(path)),
            Self::Remember { note } => format!("Запоминаю: {}", crate::text::clip(note, 80)),
            Self::Open { name } => format!("Открываю {name}"),
            Self::Search { query } => format!("Ищу в интернете «{}»", crate::text::clip(query.trim(), 80)),
            Self::Page { url, part: 0 | 1 } => format!("Читаю сайт {}", web::site(url)),
            Self::Page { url, part } => format!("Читаю сайт {}, часть {part}", web::site(url)),
            Self::Helpers { tasks } => Self::helpers_title(tasks.len()),
            Self::Skill { name } => format!("Подключаю навык {}", crate::text::clip(name, 80)),
            Self::Desktop(action) => window_title(action),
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
            Self::Read { path, .. } | Self::List { path, .. } | Self::Delete { path } => {
                path.display().to_string()
            }
            Self::Move { from, to } => format!("{}\n→ {}", from.display(), to.display()),
            Self::Remember { note } => note.clone(),
            Self::Open { name } | Self::Skill { name } => name.clone(),
            Self::Search { query } => query.clone(),
            Self::Page { url, .. } => url.clone(),
            Self::Helpers { tasks } => tasks.join("\n\n"),
            Self::Desktop(action) => action.summary(),
        }
    }

    pub fn run(
        &self,
        memory: &Path,
        vision: bool,
        cancel: &AtomicBool,
    ) -> Result<Output> {
        match self {
            Self::Command { command, dir, seconds } => shell::run(command, dir, *seconds, cancel),
            Self::Read { path, .. } if files::is_image(path) && !vision => {
                anyhow::bail!("Эта модель не видит картинки")
            }
            Self::Read { path, from, lines } => files::read(path, *from, *lines),
            Self::Write { path, content } => files::write(path, content),
            Self::Edit { path, old, new, all } => files::edit(path, old, new, *all),
            Self::List { path, find, text } => files::list(path, find, text, cancel),
            Self::Move { from, to } => files::relocate(from, to),
            Self::Delete { path } => files::delete(path),
            Self::Remember { note } => {
                crate::storage::remember(memory, note)?;
                Ok(Output::text("Записано в память".into()))
            }
            Self::Open { name } => open(name, cancel),
            Self::Search { query } => web::search(query).map(Output::text),
            Self::Page { url, part } => web::page(url, *part).map(Output::text),
            Self::Desktop(_) | Self::Helpers { .. } | Self::Skill { .. } => {
                anyhow::bail!("Это действие выполняет другой модуль")
            }
        }
    }
}

fn open(name: &str, cancel: &AtomicBool) -> Result<Output> {
    if !cfg!(windows) {
        anyhow::bail!("Открывать программы можно только в Windows")
    }
    // PowerShell считает типографские кавычки обычными.
    let quoted = name.replace(['\'', '‘', '’', '‚', '‛'], "''");
    let script = format!(
        "$n='{quoted}'\n$a=@(Get-StartApps | Where-Object {{ $_.Name.IndexOf($n,[StringComparison]::OrdinalIgnoreCase) -ge 0 }} | Sort-Object {{ $_.Name.Length }})\n\
         if(!$a){{ Write-Output \"Программа не найдена в меню Пуск\"; cmd /c exit 1 }} else {{ Start-Process ('shell:AppsFolder\\'+$a[0].AppID); Write-Output ('Открыта: '+$a[0].Name+'. Окно покажет look') }}"
    );
    shell::run(&script, &crate::paths::home(), 30, cancel)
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
        Access { mode, web, windows: true, helpers: 3 }
    }

    #[test]
    fn every_described_tool_can_be_called() {
        let skills = [Skill {
            name: "pdf".into(),
            about: String::new(),
            path: PathBuf::new(),
            on: true,
        }];
        for schema in schemas(&access(Mode::Auto, true), &skills) {
            let f = &schema["function"];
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
            let name = f["name"].as_str().unwrap();
            get(name, args).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        let count = |access: Access| schemas(&access, &[]).len();
        assert_eq!(schemas(&access(Mode::Chat, false), &skills).len(), 2);
        assert_eq!((count(access(Mode::Chat, false)), count(access(Mode::Chat, true))), (1, 4));
        let whole = access(Mode::Ask, true);
        assert_eq!(count(Access { helpers: 0, ..whole }) + 1, count(whole));
        assert!(count(Access { windows: false, ..whole }) < count(whole) - 5);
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
        assert_eq!(risk("look", json!({"window_id":1})), Risk::Free);
        assert_eq!(risk("web_search", json!({"query":"погода"})), Risk::Free);
        assert_eq!(risk("use_skill", json!({"name":"pdf"})), Risk::Free);
        assert_eq!(risk("open_page", json!({"url":"example.com"})), Risk::Ask);
        assert_eq!(risk("open_app", json!({"name":"Блокнот"})), Risk::Free);
        assert_eq!(risk("open_app", json!({"name":"steam"})), Risk::Ask);
        assert_eq!(risk("click", json!({"window_id":1,"x":1,"y":1})), Risk::Ask);
        assert!(matches!(risk("move_path", json!({"from":"a","to":"~/.ssh/a"})), Risk::Danger(_)));
        std::fs::remove_dir(dir).unwrap();
    }
}
