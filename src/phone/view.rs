//! Что видит телефон. Ключи JSON должны совпадать с android/app/src/main/java/app/localpc/data/Wire.kt.
use crate::{
    agent::{Stage, State, kinds},
    catalog,
    desk::{Desk, models, story},
    diff::{Diff, Side},
    host::Status,
    storage::{ChatMessage, ChatThread, Mode, Outcome, Role},
    text::clip,
};
use serde::Serialize;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::Path,
    sync::Arc,
};

const LONGEST: usize = 6000;

#[derive(Serialize)]
pub struct Home {
    pc: String,
    version: &'static str,
    chats: Vec<Row>,
    projects: Vec<Project>,
    models: Vec<Model>,
    engine: Engine,
    mode: Mode,
    think: bool,
    web: bool,
    voice: Hearing,
    skills: Vec<Skill>,
}

/// Готов ли компьютер разбирать речь с телефона.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "lowercase", tag = "state", content = "part")]
pub enum Hearing {
    #[default]
    Missing,
    Loading(f32),
    Ready,
}

#[derive(Serialize)]
struct Row {
    id: String,
    title: String,
    at: i64,
    pinned: bool,
    project: String,
    busy: bool,
}

#[derive(Serialize)]
struct Project {
    id: String,
    name: String,
}

#[derive(Serialize)]
struct Model {
    id: String,
    name: String,
    about: String,
    chosen: bool,
}

#[derive(Serialize)]
struct Engine {
    state: &'static str,
    text: String,
}

#[derive(Serialize)]
struct Skill {
    name: String,
    about: String,
}

impl Home {
    pub fn of(desk: &Desk, pc: &str, voice: &Hearing) -> Self {
        let mut chats: Vec<_> = desk.all().filter(|chat| !chat.messages.is_empty()).collect();
        chats.sort_by_key(|chat| std::cmp::Reverse((chat.pinned, chat.updated_at)));
        let settings = &desk.settings;
        Self {
            pc: pc.to_owned(),
            version: env!("CARGO_PKG_VERSION"),
            chats: chats.into_iter().map(|chat| row(desk, chat)).collect(),
            projects: desk
                .projects
                .iter()
                .map(|project| Project { id: project.id.clone(), name: project.name.clone() })
                .collect(),
            models: desk.models.iter().map(|path| model(path, &settings.model_path)).collect(),
            engine: engine(&desk.agent.host.status),
            mode: settings.mode,
            think: settings.think,
            web: settings.web,
            voice: voice.clone(),
            skills: desk
                .skills
                .iter()
                .map(|skill| Skill { name: skill.name.clone(), about: clip(&skill.about, 120) })
                .collect(),
        }
    }
}

fn row(desk: &Desk, chat: &ChatThread) -> Row {
    Row {
        id: chat.id.clone(),
        title: chat.title.clone(),
        at: chat.updated_at.timestamp_millis(),
        pinned: chat.pinned,
        project: desk.project_of(chat).map(|project| project.id.clone()).unwrap_or_default(),
        busy: desk.working_on(&chat.id),
    }
}

fn model(path: &Path, chosen: &str) -> Model {
    let id = path.to_string_lossy().into_owned();
    let brief = models::brief(&models::name(&id));
    let item = catalog::ITEMS.iter().find(|item| item.path() == path);
    let (name, about) = match item {
        Some(item) => (item.title.to_owned(), brief),
        None => (brief, String::new()),
    };
    Model { name, about, chosen: id == chosen, id }
}

fn engine(status: &Status) -> Engine {
    let (state, text) = match status {
        Status::Off => ("off", String::new()),
        Status::Loading(label, Some(part)) => ("loading", format!("{label} · {:.0}%", part * 100.)),
        Status::Loading(label, None) => ("loading", label.clone()),
        Status::Ready(_) => ("ready", String::new()),
        Status::Failed(why) => ("failed", why.clone()),
    };
    Engine { state, text }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "lowercase", tag = "kind")]
enum Item {
    User { index: usize, text: String, images: Vec<String> },
    Thoughts { title: String, text: String, busy: bool },
    Answer { text: String, info: String, last: bool },
    Step(Step),
    Work { title: String, items: Vec<Item> },
    Note { text: String },
}

#[derive(Debug, Serialize)]
struct Step {
    mark: kinds::Mark,
    title: String,
    outcome: Outcome,
    request: String,
    result: String,
    markdown: bool,
    images: Vec<String>,
    change: Vec<Line>,
    added: usize,
    removed: usize,
}

/// Строка правки. Без `side` — пропуск.
#[derive(Debug, Serialize)]
struct Line {
    side: Option<Side>,
    text: String,
}

fn lines(diff: &Diff) -> Vec<Line> {
    let line = |row: Option<(Side, &str)>| match row {
        Some((side, text)) => Line { side: Some(side), text: clip(text, 400) },
        None => Line { side: None, text: String::new() },
    };
    diff.rows().into_iter().map(line).collect()
}

/// Что происходит в чате прямо сейчас.
#[derive(Serialize)]
struct Doing {
    busy: bool,
    text: Option<String>,
    helpers: Vec<Helper>,
    ask: Option<Ask>,
    waiting: Option<String>,
}

#[derive(Serialize)]
struct Helper {
    task: String,
    stage: &'static str,
    note: String,
}

#[derive(Serialize)]
struct Ask {
    id: u64,
    title: String,
    detail: String,
    danger: Option<&'static str>,
    more: Option<&'static str>,
    place: String,
    change: Vec<Line>,
}

fn doing(desk: &Desk, chat: &ChatThread) -> Doing {
    if !desk.working_on(&chat.id) {
        return Doing { busy: false, text: None, helpers: Vec::new(), ask: None, waiting: None };
    }
    let helpers = desk.agent.helpers().iter().map(|helper| Helper {
        task: helper.task.split_whitespace().collect::<Vec<_>>().join(" "),
        stage: match helper.stage {
            Stage::Waiting => "waiting",
            Stage::Working => "working",
            Stage::Done => "done",
            Stage::Failed => "failed",
        },
        note: helper.note.clone(),
    });
    let ask = desk.asking().map(|question| {
        let change = question.change();
        let detail = if question.detail == question.title || change.is_some() {
            String::new()
        } else {
            clip(&question.detail, LONGEST)
        };
        Ask {
            id: question.id,
            title: question.title.clone(),
            detail,
            danger: question.danger,
            more: match question.danger {
                Some(_) => None,
                None if question.window => Some(question.place()),
                None => Some("До конца задачи"),
            },
            place: change.as_ref().map(|(place, ..)| place.clone()).unwrap_or_default(),
            change: change.map(|(_, old, new)| lines(&Diff::new(old, new))).unwrap_or_default(),
        }
    });
    let waiting = desk.agent.addition.as_ref().map(|message| match message.content.trim() {
        "" => "Картинка".to_owned(),
        text => clip(text, 200),
    });
    Doing { busy: true, text: story::activity(desk), helpers: helpers.collect(), ask, waiting }
}

/// Чат, готовый к отправке. Куски, которые не менялись, второй раз не готовятся.
#[derive(Clone, Default)]
pub struct Thread {
    pub head: String,
    pub items: Vec<Arc<str>>,
    stamps: Vec<u64>,
}

impl Thread {
    /// Готовит чат заново, опираясь на прошлый вид. `None` — чата больше нет.
    pub fn of(desk: &Desk, id: &str, before: &Self) -> Option<Self> {
        let chat = desk.chat(id)?;
        let live = desk.working_on(id);
        let mut next = Self {
            head: serde_json::json!({
                "id": chat.id,
                "title": chat.title,
                "project": chat.project,
                "pinned": chat.pinned,
                "doing": doing(desk, chat),
            })
            .to_string(),
            ..Self::default()
        };
        let messages = &chat.messages;
        let mut works = story::works(messages, live).into_iter().peekable();
        let mut index = 0;
        while index < messages.len() {
            let work = works.next_if(|work| work.steps.start == index);
            let end = work.as_ref().map_or(index + 1, |work| work.steps.end);
            let last = end == messages.len();
            let mut hasher = DefaultHasher::new();
            (index, end, last, live, desk.settings.stats).hash(&mut hasher);
            if live && last {
                matches!(desk.agent.state, State::Thinking { tool: Some(_), .. }).hash(&mut hasher);
            }
            for message in &messages[index..end] {
                stamp(message, &mut hasher);
            }
            let stamp = hasher.finish();
            let place = next.items.len();
            let same = before.stamps.get(place) == Some(&stamp);
            let text = match before.items.get(place).filter(|_| same) {
                Some(text) => text.clone(),
                None => {
                    let mut items = Vec::new();
                    for at in index..end {
                        show(desk, chat, at, live, &mut items);
                    }
                    let items = match work {
                        Some(work) => vec![Item::Work { title: work.title, items }],
                        None => items,
                    };
                    serde_json::to_string(&items).unwrap_or_else(|_| "[]".into()).into()
                }
            };
            next.items.push(text);
            next.stamps.push(stamp);
            index = end;
        }
        Some(next)
    }

    /// С какого куска телефону нужно обновить чат.
    pub fn changed_since(&self, before: &Self) -> Option<usize> {
        let from = self.items.iter().zip(&before.items).take_while(|(a, b)| a == b).count();
        let same = from == self.items.len() && from == before.items.len();
        (!same || self.head != before.head).then_some(from)
    }
}

fn stamp(message: &ChatMessage, hasher: &mut DefaultHasher) {
    message.created_at.hash(hasher);
    (message.content.len(), message.thinking.len(), message.calls.len()).hash(hasher);
    (message.took.to_bits(), message.images.len(), message.notice.as_deref()).hash(hasher);
    ((message.thought * 2.) as u32).hash(hasher);
}

fn show(desk: &Desk, chat: &ChatThread, index: usize, live: bool, items: &mut Vec<Item>) {
    let message = &chat.messages[index];
    let last = index + 1 == chat.messages.len();
    let live = live && last;
    match message.role {
        Role::System => (),
        Role::User => items.push(Item::User {
            index,
            text: message.content.clone(),
            images: message.images.clone(),
        }),
        Role::Tool => items.extend(step(chat, index).map(Item::Step)),
        Role::Assistant => {
            let acting = story::acting(message, live, &desk.agent.state);
            let aside = acting && message.content.chars().count() < story::ASIDE;
            let plan = if aside { message.content.trim() } else { "" };
            let thinking = message.thinking.trim();
            if !thinking.is_empty() || !plan.is_empty() {
                let busy = live && message.content.is_empty() && !acting;
                let text = [thinking, plan].into_iter().filter(|text| !text.is_empty());
                items.push(Item::Thoughts {
                    title: story::thoughts(message, busy),
                    text: text.collect::<Vec<_>>().join("\n\n"),
                    busy,
                });
            }
            if !message.content.is_empty() && !aside {
                let worked = index > 0 && chat.messages[index - 1].role == Role::Tool;
                let took = if worked { 0. } else { message.took };
                let done = !live && desk.settings.stats && message.took > 0.;
                let info = if done { story::pace(took, message.speed) } else { String::new() };
                let last = last && !live;
                items.push(Item::Answer { text: message.content.clone(), info, last });
            }
            items.extend(message.notice.clone().map(|text| Item::Note { text }));
        }
    }
}

fn step(chat: &ChatThread, index: usize) -> Option<Step> {
    let message = &chat.messages[index];
    let result = message.tool.as_ref()?;
    let call = story::call_of(&chat.messages, index);
    let kind = kinds::of(call.map_or("", |call| &call.name));
    let fine = result.outcome == Outcome::Ok;
    let diff = call.filter(|_| kind.shape == kinds::Shape::Change).and_then(story::change_of);
    let markdown = fine && kind.shape == kinds::Shape::Text;
    let request = if diff.is_some() || markdown { None } else { call };
    let quiet = diff.is_some() && fine;
    Some(Step {
        mark: kind.mark,
        title: result.title.clone(),
        outcome: result.outcome,
        request: request.map(|c| clip(&story::pretty(&c.arguments), LONGEST)).unwrap_or_default(),
        result: if quiet { String::new() } else { clip(message.content.trim(), LONGEST) },
        markdown,
        images: message.images.clone(),
        added: diff.as_ref().map_or(0, |diff| diff.added),
        removed: diff.as_ref().map_or(0, |diff| diff.removed),
        change: diff.as_ref().map(lines).unwrap_or_default(),
    })
}
