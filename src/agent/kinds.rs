use {Mark::*, Nature::*, Shape::*};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mark {
    Terminal,
    File,
    Create,
    Edit,
    Search,
    Folder,
    Trash,
    Memory,
    Globe,
    Play,
    Eye,
    Pointer,
    Keyboard,
    Window,
    Helpers,
    Skill,
    Phone,
    Clock,
    #[default]
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nature {
    Looks,
    Checks,
    Inputs,
    Changes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Plain,
    Text,
    Change,
}

#[derive(Clone, Copy, Debug)]
pub struct Kind {
    pub name: &'static str,
    pub label: &'static str,
    pub mark: Mark,
    pub nature: Nature,
    pub shape: Shape,
}

pub const HELPERS: &str = "ask_helpers";
pub const SKILL: &str = "use_skill";
pub const PLAN: &str = "plan";
pub const BROWSER: &str = "browser";
pub const PHONE: &str = "send_to_phone";
pub const SCHEDULE: &str = "schedule";
pub const PLANS: &str = "plans";
pub const POWER: &str = "turn_off_pc";
pub const UNDO: &str = "undo_changes";
pub const LEARN: &str = "save_skill";
pub const WAIT: &str = "wait";
pub const RECALL: &str = "search_chats";
const FOREIGN: &str = crate::mcp::USE;

const fn kind(
    name: &'static str,
    label: &'static str,
    mark: Mark,
    nature: Nature,
    shape: Shape,
) -> Kind {
    Kind { name, label, mark, nature, shape }
}

const ALL: &[Kind] = &[
    kind("run_command", "Команда", Terminal, Looks, Plain),
    kind("read_file", "Чтение файла", File, Looks, Plain),
    kind("write_file", "Запись файла", Create, Changes, Change),
    kind("edit_file", "Правка файла", Edit, Changes, Change),
    kind("list_files", "Поиск файлов", Search, Looks, Plain),
    kind("move_path", "Перемещение", Folder, Changes, Plain),
    kind("delete_path", "Удаление", Trash, Changes, Plain),
    kind(UNDO, "Возврат файлов", Edit, Changes, Plain),
    kind(PHONE, "Отправка на телефон", Phone, Changes, Plain),
    kind("remember", "Запись в память", Memory, Changes, Plain),
    kind(SCHEDULE, "Расписание", Clock, Changes, Plain),
    kind(PLANS, "Расписание", Clock, Changes, Plain),
    kind(POWER, "Выключение компьютера", Clock, Changes, Plain),
    kind(RECALL, "Поиск по прошлым чатам", Memory, Looks, Text),
    kind("web_search", "Поиск в интернете", Globe, Looks, Text),
    kind("open_page", "Чтение сайта", Globe, Looks, Text),
    kind("open_site", "Открытие сайта", Globe, Changes, Plain),
    kind("play_video", "Включение видео", Play, Changes, Plain),
    kind(HELPERS, "Помощники", Helpers, Looks, Text),
    kind(SKILL, "Навык", Skill, Looks, Text),
    kind(LEARN, "Новый навык", Skill, Changes, Plain),
    kind(PLAN, "План", Other, Looks, Plain),
    kind(WAIT, "Ожидание", Clock, Checks, Plain),
    kind(BROWSER, "Действие на сайте", Globe, Inputs, Plain),
    kind("open_app", "Открытие программы", Window, Changes, Plain),
    kind("window", "Управление окном", Window, Changes, Plain),
    kind("focus_window", "Переход в окно", Window, Looks, Plain),
    kind("list_windows", "Список окон", Eye, Checks, Plain),
    kind("look", "Осмотр окна", Eye, Checks, Plain),
    kind("click", "Клик", Pointer, Inputs, Plain),
    kind("type_text", "Ввод текста", Keyboard, Inputs, Plain),
    kind("press_key", "Нажатие клавиши", Keyboard, Inputs, Plain),
    kind("scroll", "Прокрутка", Pointer, Inputs, Plain),
    kind("drag", "Перетаскивание", Pointer, Inputs, Plain),
    kind(crate::mcp::FIND, "Поиск инструмента", Search, Looks, Plain),
    kind(FOREIGN, "Инструмент сервера", Other, Changes, Plain),
];

const UNKNOWN: Kind = kind("", "Действие", Other, Changes, Plain);

pub fn of(name: &str) -> &'static Kind {
    let name = if super::foreign::named(name) { FOREIGN } else { name };
    ALL.iter().find(|kind| kind.name == name).unwrap_or(&UNKNOWN)
}
