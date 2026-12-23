//! Что предложить под законченной задачей.
use super::Desk;
use crate::{
    agent::undo::{begins, lasting, number, span},
    storage::ChatThread,
};
use anyhow::{Context, Result, ensure};

#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    /// Номер задачи для `Desk::undo`.
    pub task: String,
    /// Сколько файлов ещё можно вернуть.
    pub files: usize,
    /// Файлы уже возвращали.
    pub done: bool,
    /// Чего вернуть не получится. Эти слова стоят рядом с кнопкой.
    pub note: String,
}

impl Desk {
    /// Предложение под задачей, которая кончается сообщением `last`. Пока задача идёт, его нет.
    pub fn offer(&self, chat: &ChatThread, last: usize) -> Option<Offer> {
        let messages = &chat.messages;
        let ends = messages.get(last + 1).map_or(!self.working_on(&chat.id), begins);
        let ask = messages.get(..=last)?.iter().rev().find(|message| begins(message));
        let task = number(ask.filter(|_| ends)?);
        let outlook = self.store.journal.outlook(&chat.id, task)?;
        let files = outlook.files.len();
        let mut note = Vec::new();
        if !lasting(span(messages, task)).is_empty() {
            note.push("Команды и действия в окнах и на сайтах отменить нельзя".to_owned());
        }
        if !outlook.lost.is_empty() {
            note.push(format!("Без запасной копии из-за размера: {}", outlook.lost.len()));
        }
        let offer = Offer { task: task.to_string(), files, done: outlook.done, note: note.join(". ") };
        (files > 0 || offer.done || !outlook.lost.is_empty()).then_some(offer)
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
