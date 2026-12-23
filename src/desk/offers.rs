//! Что предложить под законченной задачей.
use super::Desk;
use crate::{
    agent::{
        lesson::worthy,
        undo::{begins, lasting, number, span},
    },
    storage::{ChatThread, Mode},
};
use anyhow::{Context, Result, ensure};

/// Кнопка «Запомнить» отправляет помощнику эту просьбу.
pub const TEACH: &str = "Запомни, как это делать";

#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    /// Номер задачи для `Desk::undo`.
    pub task: String,
    /// Сколько файлов ещё можно вернуть.
    pub files: usize,
    /// Всё, что можно, уже вернули.
    pub done: bool,
    /// Чего вернуть не получится. Эти слова стоят рядом с кнопкой.
    pub note: String,
    /// Из этой задачи получится навык.
    pub teach: bool,
}

impl Desk {
    /// Предложение под задачей, которая кончается сообщением `last`. Пока задача идёт, его нет.
    pub fn offer(&self, chat: &ChatThread, last: usize) -> Option<Offer> {
        let messages = &chat.messages;
        let ends = messages.get(last + 1).map_or(!self.working_on(&chat.id), begins);
        let ask = messages.get(..=last)?.iter().rev().find(|message| begins(message));
        let task = number(ask.filter(|_| ends)?);
        let own = span(messages, task);
        let latest = last + 1 == messages.len() && self.settings.mode != Mode::Chat;
        let teach = latest && worthy(own);
        let outlook = self.store.journal.outlook(&chat.id, task).unwrap_or_default();
        let files = outlook.files.len();
        let mut note = Vec::new();
        if files > 0 && !lasting(own).is_empty() {
            note.push("Команды и действия в окнах и на сайтах отменить нельзя".to_owned());
        }
        if !outlook.lost.is_empty() {
            note.push(format!("Без запасной копии из-за размера: {}", outlook.lost.len()));
        }
        let done = outlook.done && files == 0;
        let offer = Offer { task: task.to_string(), files, done, note: note.join(". "), teach };
        (files > 0 || done || teach || !offer.note.is_empty()).then_some(offer)
    }

    /// Возвращает файлы, какими они были до этой задачи. Итог появится в чате ответом помощника.
    pub fn undo(&mut self, id: &str, task: &str) -> Result<()> {
        ensure!(self.agent.idle(), "Помощник занят, подождите, пока он закончит");
        self.chat_mut(id)?;
        let task = task.parse().context("Такой задачи нет")?;
        self.reshaped = true;
        self.agent.chat_id = id.to_owned();
        self.with_agent(|a, chat, env| a.undo(chat, env, task)).context("Этого чата уже нет")??;
        self.save()
    }
}
