//! Выполняет то, о чём попросил телефон.
use super::{
    inbox::Inbox,
    server::OLD,
    wire::{Done, Order, Verdict},
};
use crate::{
    agent::Decision,
    desk::Desk,
    storage::{ChatMessage, Role},
};
use anyhow::{Context, Result, bail, ensure};
use std::path::PathBuf;

const LONGEST: usize = 100_000;
const PICTURES: usize = 6;
const FILES: usize = 20;

fn message(text: String, images: Vec<String>) -> Result<ChatMessage> {
    ensure!(text.chars().count() <= LONGEST, "Слишком длинное сообщение");
    ensure!(images.len() <= PICTURES, "Не больше шести картинок в сообщении");
    let mut message = ChatMessage::new(Role::User, text.trim());
    message.images = images;
    Ok(message)
}

/// Файлы уже лежат на компьютере, помощнику нужны только пути к ним.
fn mention(text: &str, files: &[PathBuf]) -> String {
    let paths = files.iter().map(|path| format!("\"{}\"", path.display()));
    let text = Some(text.trim().to_owned()).filter(|text| !text.is_empty());
    text.into_iter().chain(paths).collect::<Vec<_>>().join("\n")
}

pub fn carry_out(desk: &mut Desk, inbox: &mut Inbox, order: Order) -> Result<Done> {
    let mut done = Done::default();
    match order {
        Order::Send { chat, project, text, images, files } => {
            ensure!(files.len() <= FILES, "Не больше {FILES} файлов в сообщении");
            for name in &images {
                let path = desk.store.image_path(name);
                ensure!(path.is_some_and(|path| path.is_file()), "Картинка не дошла, отправьте ещё раз");
            }
            let message = message(mention(&text, &inbox.land(&files)?), images)?;
            done.chat = if chat.is_empty() {
                desk.start(&project, message)?
            } else {
                desk.send(&chat, message)?;
                chat
            };
            inbox.forget(&files);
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
        Order::Resume { chat } => desk.resume(&chat)?,
        Order::Undo { chat, task } => desk.undo(&chat, &task)?,
        Order::Decide { question, answer } => {
            let asked = desk.asking().context("Помощник уже ни о чём не спрашивает")?;
            ensure!(asked.id == question, "Это уже другой вопрос, посмотрите ещё раз");
            ensure!(
                asked.danger.is_none() || !matches!(answer, Verdict::More),
                "Опасное действие разрешается только один раз"
            );
            desk.decide(match answer {
                Verdict::Once => Decision::Once,
                Verdict::More => Decision::More,
                Verdict::Deny => Decision::Deny,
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
        Order::Engine { on: true } => {
            ensure!(!desk.settings.model_path.is_empty(), "Сначала выберите модель");
            desk.start_model();
        }
        Order::Engine { on: false } => desk.stop_model("Модель остановили с телефона"),
        Order::Set { mode, think, web } => {
            let settings = &mut desk.settings;
            settings.mode = mode.unwrap_or(settings.mode);
            settings.think = think.unwrap_or(settings.think);
            settings.web = web.unwrap_or(settings.web);
        }
        Order::Voice | Order::Stay => bail!("Это делает само приложение"),
        Order::Parcel { id } => desk.agent.parcels.settle(&id),
        Order::Discard { files } => inbox.forget(&files),
        Order::Unknown => bail!(OLD),
    }
    Ok(done)
}
