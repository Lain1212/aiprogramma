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
                let _ = |it: Self| match it { $(Self::$variant => (),)* };
                if book.new_word(stringify!($name)) {
                    book.choice(stringify!($name), &[$((stringify!($variant), Self::$variant)),*]);
                }
            }
        }

        wire! { $($rest)* }
    };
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
        parcels: Vec<Parcel>,
        door: Option<Door>,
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

    struct Hearing {
        state: Ears,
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
        offers: Vec<Offer>,
    }

    struct Goal {
        text: String,
        plan: Vec<Point>,
        steps: usize,
        paused: bool,
    }

    struct Point {
        text: String,
        done: bool,
    }

    struct Offer {
        after: usize,
        task: String,
        files: usize,
        done: bool,
        note: String,
        teach: bool,
    }

    struct Doing {
        busy: bool,
        text: Option<String>,
        helpers: Vec<Helper>,
        ask: Option<Ask>,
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
        danger: Option<String>,
        more: Option<String>,
        place: String,
        change: Vec<DiffLine>,
    }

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

    union Order by "do" {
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
        Resume { chat: String },
        Undo { chat: String, task: String },
        Decide { question: u64, answer: Verdict },
        Rename { chat: String, title: String },
        Pin { chat: String, on: bool },
        Move { chat: String, project: String },
        Delete { chat: String },
        Model { id: String },
        Engine { on: bool },
        Set { mode: Option<Mode>, think: Option<bool>, web: Option<bool> },
        Voice,
        Stay,
        Parcel { id: String },
        Discard { files: Vec<String> },
    }

    enum Verdict { Deny, Once, More }

    struct Done {
        chat: String,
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

#[cfg(test)]
wire! {
    struct News {
        home: Option<Home>,
        chat: Option<Head>,
        from: usize,
        items: Vec<Vec<Item>>,
        gone: bool,
    }
}
