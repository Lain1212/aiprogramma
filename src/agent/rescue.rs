use super::{Agent, Env, State, config};
use crate::{
    host::Status,
    runtime::Ready,
    storage::{ChatMessage, ChatThread, Role},
};

/// Показывается в чате отдельной строкой. Модели она не отправляется.
pub(super) const REVIVED: &str = "Модель упала и перезапущена, продолжаю";

/// Движок упал посреди задачи: сделанное остаётся, недописанное начнётся заново.
impl Agent {
    /// Готовая модель. Если её ещё нет, задача ждёт запуска.
    pub(super) fn model(&mut self, chat: &mut ChatThread, env: &Env) -> Option<Ready> {
        if let Some(ready) = self.host.ready() {
            return Some(ready.clone());
        }
        if !self.host.running() {
            self.host.start(config(env.settings));
        }
        match &self.host.status {
            Status::Failed(error) => {
                let error = error.clone();
                self.finish(chat, Some(error));
            }
            _ => self.state = State::Waiting,
        }
        None
    }

    /// Без модели дальше никак. Действие и вопрос пользователю могут закончиться и без неё.
    pub(super) fn needs_model(&self) -> bool {
        match (&self.state, &self.crew) {
            (State::Waiting | State::Thinking { .. }, _) => true,
            (State::Working(_), Some(crew)) => crew.listens(),
            _ => false,
        }
    }

    pub(super) fn fallen(&mut self, chat: &mut ChatThread) {
        if self.idle() {
            return;
        }
        self.turn.fell = true;
        if !self.needs_model() || matches!(self.state, State::Waiting) {
            return;
        }
        match &mut self.crew {
            Some(crew) => crew.rewind(),
            None => {
                if self.musing().is_some() {
                    chat.messages.pop();
                } else {
                    self.take_back(chat);
                }
                self.turn.steps -= 1;
            }
        }
        self.state = State::Waiting;
    }

    pub(super) fn revived(&mut self, chat: &mut ChatThread, env: &Env) {
        self.warmed = None;
        if std::mem::take(&mut self.turn.fell) {
            let mut line = ChatMessage::new(Role::Assistant, "");
            line.notice = Some(REVIVED.into());
            let at = self.turn.way.make_room(chat.messages.len());
            chat.messages.insert(at, line);
        }
        if !matches!(self.state, State::Waiting) {
            return;
        }
        if self.crew.is_some() {
            self.help(chat, env);
        } else if !self.heed(chat, env) {
            self.generate(chat, env);
        }
    }
}
