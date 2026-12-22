//! О чём телефон может попросить.
use crate::{
    agent::Decision,
    desk::Desk,
    storage::{ChatMessage, Mode, Role},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

const LONGEST: usize = 100_000;
const PICTURES: usize = 6;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase", tag = "do")]
pub enum Order {
    Send {
        #[serde(default)]
        chat: String,
        #[serde(default)]
        project: String,
        #[serde(default)]
        text: String,
        #[serde(default)]
        images: Vec<String>,
    },
    Edit { chat: String, index: usize, text: String },
    Retry { chat: String },
    Stop { chat: String },
    Decide { question: u64, answer: Answer },
    Rename { chat: String, title: String },
    Pin { chat: String, on: bool },
    Move { chat: String, project: String },
    Delete { chat: String },
    Model { id: String },
    Set { mode: Option<Mode>, think: Option<bool>, web: Option<bool> },
    /// Скачать на компьютер модель, которая разбирает речь.
    Voice,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Answer {
    Once,
    More,
    Deny,
}

#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Done {
    /// В каком чате продолжать.
    pub chat: String,
    /// Что вернуть в поле ввода.
    pub text: String,
}

fn message(text: String, images: Vec<String>) -> Result<ChatMessage> {
    ensure!(text.chars().count() <= LONGEST, "Слишком длинное сообщение");
    ensure!(images.len() <= PICTURES, "Не больше шести картинок в сообщении");
    let mut message = ChatMessage::new(Role::User, text.trim());
    message.images = images;
    Ok(message)
}

pub fn carry_out(desk: &mut Desk, order: Order) -> Result<Done> {
    let mut done = Done::default();
    match order {
        Order::Send { chat, project, text, images } => {
            for name in &images {
                let path = desk.store.image_path(name);
                ensure!(path.is_some_and(|path| path.is_file()), "Картинка не дошла, отправьте ещё раз");
            }
            let message = message(text, images)?;
            done.chat = if chat.is_empty() {
                desk.start(&project, message)?
            } else {
                desk.send(&chat, message)?;
                chat
            };
        }
        Order::Edit { chat, index, text } => {
            ensure!(!text.trim().is_empty(), "Пустое сообщение");
            desk.rewrite(&chat, index, message(text, Vec::new())?)?;
        }
        Order::Retry { chat } => desk.retry(&chat)?,
        Order::Stop { chat } => {
            if desk.working_on(&chat) {
                desk.stop("Остановлено с телефона");
                // Дополнение, которое не успело дойти до помощника, не должно пропасть.
                if let Some(waiting) = desk.agent.addition.take() {
                    done.text = waiting.content;
                    waiting.images.iter().for_each(|name| desk.forget_picture(name));
                }
            }
        }
        Order::Decide { question, answer } => {
            let asked = desk.asking().context("Помощник уже ни о чём не спрашивает")?;
            ensure!(asked.id == question, "Это уже другой вопрос, посмотрите ещё раз");
            ensure!(
                asked.danger.is_none() || !matches!(answer, Answer::More),
                "Опасное действие разрешается только один раз"
            );
            desk.decide(match answer {
                Answer::Once => Decision::Once,
                Answer::More => Decision::More,
                Answer::Deny => Decision::Deny,
            });
        }
        Order::Rename { chat, title } => {
            let title: String = title.trim().chars().take(80).collect();
            ensure!(!title.is_empty(), "Пустое название");
            desk.change(&chat, |chat| chat.title = title)?;
        }
        Order::Pin { chat, on } => desk.change(&chat, |chat| chat.pinned = on)?,
        Order::Move { chat, project } => {
            let known = project.is_empty() || desk.projects.iter().any(|p| p.id == project);
            ensure!(known, "Этого проекта уже нет");
            desk.file(&chat, &project)?;
        }
        Order::Delete { chat } => desk.delete(&chat)?,
        Order::Model { id } => {
            // Только из списка: с телефона нельзя подсунуть компьютеру чужой файл.
            let path = desk.models.iter().find(|path| path.to_string_lossy() == id);
            let path = path.context("Этой модели на компьютере уже нет")?.clone();
            desk.choose_model(&path);
        }
        Order::Set { mode, think, web } => {
            let settings = &mut desk.settings;
            settings.mode = mode.unwrap_or(settings.mode);
            settings.think = think.unwrap_or(settings.think);
            settings.web = web.unwrap_or(settings.web);
        }
        Order::Voice => bail!("Голос скачивает приложение"),
    }
    Ok(done)
}
