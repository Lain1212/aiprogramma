//! Всё, о чём говорят телефон и компьютер. Описано один раз: Kotlin для телефона получается отсюда же,
//! и проверка в `kotlin.rs` не даст им разойтись.
//!
//! У каждого поля есть значение по умолчанию, а неизвестное пропускается. Поэтому телефон и компьютер
//! разных версий понимают друг друга во всём, что знают оба.
#[cfg(test)]
use super::kotlin::{Book, Field, Shape};
use crate::{
    agent::{Stage, kinds::Mark},
    diff::Side,
    storage::{Mode, Outcome},
};

macro_rules! wire {
    () => {};
    (
        $(#[doc = $about:expr])*
        struct $name:ident {
            $($(#[doc = $note:expr])* $field:ident: $kind:ty),* $(,)?
        }
        $($rest:tt)*
    ) => {
        $(#[doc = $about])*
        #[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
        #[serde(default)]
        pub struct $name {
            $($(#[doc = $note])* pub $field: $kind,)*
        }

        #[cfg(test)]
        impl Shape for $name {
            fn name() -> String {
                stringify!($name).into()
            }

            fn blank() -> String {
                concat!(stringify!($name), "()").into()
            }

            fn describe(book: &mut Book) {
                if book.new_word(stringify!($name)) {
                    $(<$kind>::describe(book);)*
                    let fields = [$(field!($(#[doc = $note])* $field: $kind)),*];
                    book.class(&[$($about),*], stringify!($name), &fields);
                }
            }
        }

        wire! { $($rest)* }
    };
    (
        $(#[doc = $about:expr])*
        enum $name:ident { $first:ident $(, $next:ident)* $(,)? }
        $($rest:tt)*
    ) => {
        $(#[doc = $about])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
        #[serde(rename_all = "lowercase")]
        pub enum $name {
            #[default]
            $first,
            $($next,)*
        }

        wire! { known $name { $first $(, $next)* } $($rest)* }
    };
    // Перечисление, которое живёт в другом модуле.
    (known $name:ident { $($variant:ident),* $(,)? } $($rest:tt)*) => {
        #[cfg(test)]
        impl Shape for $name {
            fn name() -> String {
                stringify!($name).into()
            }

            fn blank() -> String {
                format!("{}.{:?}", stringify!($name), Self::default())
            }

            fn describe(book: &mut Book) {
                // Новый вариант не соберётся, пока его не назовут и здесь.
                let _ = |it: Self| match it { $(Self::$variant => (),)* };
                if book.new_word(stringify!($name)) {
                    book.choice(stringify!($name), &[$((stringify!($variant), Self::$variant)),*]);
                }
            }
        }

        wire! { $($rest)* }
    };
    // Одно из нескольких. Что именно, говорит поле `$tag`.
    (
        $(#[doc = $about:expr])*
        union $name:ident by $tag:literal {
            $(
                $(#[doc = $note:expr])*
                $variant:ident $({ $($field:ident: $kind:ty),* $(,)? })?
            ),* $(,)?
        }
        $($rest:tt)*
    ) => {
        $(#[doc = $about])*
        #[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
        #[serde(rename_all = "lowercase", tag = $tag)]
        pub enum $name {
            $(
                $(#[doc = $note])*
                $variant $({ $(#[serde(default)] $field: $kind),* })?,
            )*
            /// Собеседник новее и знает больше.
            #[default]
            #[serde(other)]
            Unknown,
        }

        #[cfg(test)]
        impl Shape for $name {
            fn name() -> String {
                stringify!($name).into()
            }

            fn blank() -> String {
                concat!(stringify!($name), ".Unknown").into()
            }

            fn describe(book: &mut Book) {
                if book.new_word(stringify!($name)) {
                    $($($(<$kind>::describe(book);)*)?)*
                    book.union(&[$($about),*], stringify!($name), $tag, &[
                        $((
                            &[$($note),*] as &[&str],
                            stringify!($variant),
                            &[$($(field!($field: $kind)),*)?] as &[Field],
                        )),*
                    ]);
                }
            }
        }

        wire! { $($rest)* }
    };
}

#[cfg(test)]
macro_rules! field {
    ($(#[doc = $note:expr])* $name:ident: $kind:ty) => {
        Field {
            notes: &[$($note),*],
            name: stringify!($name),
            kind: <$kind>::name(),
            blank: <$kind>::blank(),
        }
    };
}

wire! {
    struct Home {
        pc: String,
        version: String,
        chats: Vec<ChatRow>,
        projects: Vec<Project>,
        models: Vec<Model>,
        engine: Engine,
        mode: Mode,
        think: bool,
        web: bool,
        voice: Hearing,
        skills: Vec<Skill>,
        /// Файлы, которые помощник предлагает сохранить на телефоне.
        parcels: Vec<Parcel>,
        /// Как найти компьютер не из дома. Пусто, если это выключено или ещё не готово.
        door: Option<Door>,
        /// Компьютер вот-вот выключится или уснёт. Передумать просит `Stay`.
        leaving: Option<String>,
    }

    struct ChatRow {
        id: String,
        title: String,
        at: i64,
        pinned: bool,
        project: String,
        busy: bool,
    }

    struct Project {
        id: String,
        name: String,
    }

    struct Model {
        id: String,
        name: String,
        about: String,
        chosen: bool,
    }

    struct Engine {
        state: Power,
        text: String,
    }

    enum Power { Off, Loading, Ready, Failed }

    struct Skill {
        name: String,
        about: String,
    }

    /// Готов ли компьютер разбирать речь с телефона.
    struct Hearing {
        state: Ears,
        /// Какая часть уже скачана.
        part: Option<f32>,
    }

    enum Ears { Missing, Loading, Ready }

    struct Parcel {
        id: String,
        name: String,
        bytes: u64,
    }

    struct Door {
        id: String,
        relay: String,
    }

    known Mode { Chat, Ask, Auto }

    struct Head {
        id: String,
        title: String,
        project: String,
        pinned: bool,
        doing: Doing,
        goal: Option<Goal>,
        /// Что предложить под законченными задачами.
        offers: Vec<Offer>,
    }

    /// К чему идёт помощник, пока задача не закончена. Времени здесь нет: из-за него чат уходил бы
    /// на телефон каждую секунду.
    struct Goal {
        text: String,
        plan: Vec<Point>,
        /// Сколько действий уже сделано.
        steps: usize,
        /// Работа прервалась. Продолжить её просит `Resume`.
        paused: bool,
    }

    struct Point {
        text: String,
        done: bool,
    }

    /// Что сделать с законченной задачей: вернуть файлы или запомнить, как её делать.
    struct Offer {
        /// Под каким куском переписки это показать.
        after: usize,
        /// Номер задачи для просьбы `Undo`.
        task: String,
        /// Сколько файлов можно вернуть. Ноль значит, что кнопка не нужна.
        files: usize,
        /// Файлы уже вернули, об этом стоит написать вместо кнопки.
        done: bool,
        /// Чего вернуть не получится. Показать рядом с кнопкой.
        note: String,
        /// Показать кнопку «Запомнить, как это делать». Она отправляет обычное сообщение «Запомни, как это делать».
        teach: bool,
    }

    /// Что происходит в чате прямо сейчас.
    struct Doing {
        busy: bool,
        text: Option<String>,
        helpers: Vec<Helper>,
        ask: Option<Ask>,
        /// Дополнение, которое помощник ещё не прочитал.
        waiting: Option<String>,
    }

    struct Helper {
        task: String,
        stage: Stage,
        note: String,
    }

    known Stage { Waiting, Working, Done, Failed }

    struct Ask {
        id: u64,
        title: String,
        detail: String,
        /// Чем опасно. Такое разрешают только один раз.
        danger: Option<String>,
        /// Что ещё можно разрешить заодно.
        more: Option<String>,
        place: String,
        change: Vec<DiffLine>,
    }

    /// Строка правки. Без стороны — пропуск.
    struct DiffLine {
        side: Option<Side>,
        text: String,
    }

    known Side { Same, Gone, New }

    union Item by "kind" {
        User { index: usize, text: String, images: Vec<String> },
        Thoughts { title: String, text: String, busy: bool },
        Answer { text: String, info: String, last: bool },
        Step {
            mark: Mark,
            title: String,
            outcome: Outcome,
            request: String,
            result: String,
            markdown: bool,
            images: Vec<String>,
            change: Vec<DiffLine>,
            added: usize,
            removed: usize,
        },
        Work { title: String, items: Vec<Item> },
        Note { text: String },
    }

    known Mark {
        Terminal, File, Create, Edit, Search, Folder, Trash, Memory, Globe, Play, Eye, Pointer,
        Keyboard, Window, Helpers, Skill, Phone, Clock, Other,
    }

    known Outcome { Ok, Failed, Denied }

    /// О чём телефон просит компьютер.
    union Order by "do" {
        /// Без чата — начать новый. `files` называет то, что уже отправлено через `/file`.
        Send {
            chat: String,
            project: String,
            text: String,
            images: Vec<String>,
            files: Vec<String>,
        },
        Edit { chat: String, index: usize, text: String },
        Retry { chat: String },
        Stop { chat: String },
        /// Продолжить прерванную задачу с того же места.
        Resume { chat: String },
        /// Вернуть файлы, какими они были до задачи. Итог придёт в чат ответом помощника.
        Undo { chat: String, task: String },
        Decide { question: u64, answer: Verdict },
        Rename { chat: String, title: String },
        Pin { chat: String, on: bool },
        Move { chat: String, project: String },
        Delete { chat: String },
        Model { id: String },
        /// Запустить или остановить модель.
        Engine { on: bool },
        Set { mode: Option<Mode>, think: Option<bool>, web: Option<bool> },
        /// Скачать на компьютер модель, которая разбирает речь.
        Voice,
        /// Не выключать и не усыплять компьютер.
        Stay,
        /// Файл сохранён на телефоне или не нужен.
        Parcel { id: String },
        /// Отправленные файлы передумали прикладывать.
        Discard { files: Vec<String> },
    }

    enum Verdict { Deny, Once, More }

    struct Done {
        /// В каком чате продолжать.
        chat: String,
        /// Что вернуть в поле ввода.
        text: String,
    }

    struct Knock {
        code: String,
        name: String,
    }

    struct Welcome {
        key: String,
        pc: String,
    }

    /// Чем телефон назовётся, когда придёт не из дома. Пустое имя запрещает ему это.
    struct Away {
        id: String,
    }

    struct Kept {
        name: String,
    }

    struct Heard {
        text: String,
    }

    struct Trouble {
        error: String,
    }
}

// Сервер собирает эту строку из готовых кусков, поэтому сам тип нужен только проверкам.
#[cfg(test)]
wire! {
    /// Строка из `/live`: что изменилось с прошлой строки. Пустая значит, что связь жива.
    struct News {
        home: Option<Home>,
        chat: Option<Head>,
        /// С какого куска заменить переписку.
        from: usize,
        items: Vec<Vec<Item>>,
        /// Открытого чата больше нет.
        gone: bool,
    }
}
