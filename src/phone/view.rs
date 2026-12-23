//! Что видит телефон.
use super::{
    Around,
    wire::{
        Ask, ChatRow, DiffLine, Doing, Door, Engine, Goal, Head, Helper, Home, Item, Model, Offer,
        Parcel, Point, Power, Project, Skill,
    },
};
use crate::{
    agent::{State, kinds},
    catalog,
    desk::{Desk, models, story},
    diff::{Diff, Side},
    host::Status,
    storage::{ChatMessage, ChatThread, Outcome, Role},
    text::clip,
};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::Path,
    sync::Arc,
};

const LONGEST: usize = 6000;

impl Home {
    pub fn of(desk: &Desk, pc: &str, around: &Around, door: Option<Door>) -> Self {
        let mut chats: Vec<_> = desk.all().filter(|chat| !chat.messages.is_empty()).collect();
        chats.sort_by_key(|chat| std::cmp::Reverse((chat.pinned, chat.updated_at)));
        let settings = &desk.settings;
        Self {
            pc: pc.to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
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
            voice: around.voice.clone(),
            skills: desk
                .skills
                .iter()
                .map(|skill| Skill { name: skill.name.clone(), about: clip(&skill.about, 120) })
                .collect(),
            parcels: desk
                .agent
                .parcels
                .waiting()
                .map(|parcel| Parcel {
                    id: parcel.id.clone(),
                    name: parcel.name.clone(),
                    bytes: parcel.bytes,
                })
                .collect(),
            door,
            leaving: around.leaving.clone(),
        }
    }
}

fn row(desk: &Desk, chat: &ChatThread) -> ChatRow {
    ChatRow {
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
    let (name, about) = match catalog::title(path) {
        Some(title) => (title, brief),
        None => (brief, String::new()),
    };
    Model { name, about, chosen: id == chosen, id }
}

fn engine(status: &Status) -> Engine {
    let (state, text) = match status {
        Status::Off => (Power::Off, String::new()),
        Status::Loading(label, Some(part)) => {
            (Power::Loading, format!("{label} · {:.0}%", part * 100.))
        }
        Status::Loading(label, None) => (Power::Loading, label.clone()),
        Status::Ready(_) => (Power::Ready, String::new()),
        Status::Failed(why) => (Power::Failed, why.clone()),
    };
    Engine { state, text }
}

fn lines(diff: &Diff) -> Vec<DiffLine> {
    let line = |row: Option<(Side, &str)>| match row {
        Some((side, text)) => DiffLine { side: Some(side), text: clip(text, 400) },
        None => DiffLine { side: None, text: String::new() },
    };
    diff.rows().into_iter().map(line).collect()
}

fn doing(desk: &Desk, chat: &ChatThread) -> Doing {
    if !desk.working_on(&chat.id) {
        return Doing::default();
    }
    let helpers = desk.agent.helpers().iter().map(|helper| Helper {
        task: helper.task.split_whitespace().collect::<Vec<_>>().join(" "),
        stage: helper.stage,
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
            danger: question.danger.map(str::to_owned),
            more: match question.danger {
                Some(_) => None,
                None if question.window => Some(question.place().into()),
                None => Some("До конца задачи".into()),
            },
            place: change.as_ref().map(|(place, ..)| place.clone()).unwrap_or_default(),
            change: change.map(|(_, old, new)| lines(&Diff::new(&old, &new))).unwrap_or_default(),
        }
    });
    let waiting = desk.agent.addition.as_ref().map(|message| match message.content.trim() {
        "" => "Картинка".to_owned(),
        text => clip(text, 200),
    });
    Doing { busy: true, text: story::activity(desk), helpers: helpers.collect(), ask, waiting }
}

fn goal(desk: &Desk, chat: &ChatThread) -> Option<Goal> {
    let story::Goal { text, points, steps, paused, .. } = story::goal(desk, chat)?;
    let plan = points.into_iter().map(|(text, done)| Point { text, done }).collect();
    Some(Goal { text: clip(&text, LONGEST), plan, steps, paused })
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
        let mut head = Head {
            id: chat.id.clone(),
            title: chat.title.clone(),
            project: chat.project.clone(),
            pinned: chat.pinned,
            doing: doing(desk, chat),
            goal: goal(desk, chat),
            offers: Vec::new(),
        };
        let mut next = Self::default();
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
            let offer = desk.offer(chat, end - 1);
            head.offers.extend(offer.map(|offer| Offer {
                after: place,
                task: offer.task,
                files: offer.files,
                done: offer.done,
                note: offer.note,
                teach: offer.teach,
            }));
            next.items.push(text);
            next.stamps.push(stamp);
            index = end;
        }
        next.head = serde_json::to_string(&head).ok()?;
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
        Role::Tool => items.extend(step(chat, index)),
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

fn step(chat: &ChatThread, index: usize) -> Option<Item> {
    let message = &chat.messages[index];
    let result = message.tool.as_ref()?;
    let call = story::call_of(&chat.messages, index);
    let kind = kinds::of(call.map_or("", |call| &call.name));
    let fine = result.outcome == Outcome::Ok;
    let diff = call.filter(|_| kind.shape == kinds::Shape::Change).and_then(story::change_of);
    let markdown = fine && kind.shape == kinds::Shape::Text;
    let request = if diff.is_some() || markdown { None } else { call };
    let quiet = diff.is_some() && fine;
    Some(Item::Step {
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
