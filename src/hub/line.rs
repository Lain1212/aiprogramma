//! Строка поверх любой программы: спросить о выделенном, не открывая окно.
use super::{Hub, Kind, Place};
use crate::{
    agent::Decision,
    front::Wish,
    presence::grab::{self, Grabbed},
    storage::{ChatMessage, Role},
};

#[derive(Default)]
pub struct Line {
    pub text: String,
    pub grabbed: Grabbed,
    /// Чат, где отвечает помощник. Пусто, пока ничего не спросили.
    pub chat: Option<String>,
    pub trouble: Option<String>,
}

fn question(ask: &str, grabbed: &Grabbed) -> String {
    if grabbed.text.is_empty() {
        return ask.to_owned();
    }
    let place = match grabbed.program.trim() {
        "" => String::new(),
        program => format!(" в окне «{}»", crate::text::clip(program, 80)),
    };
    format!("{ask}\n\nВыделено{place}:\n{}", grabbed.text)
}

impl Hub {
    /// Нажали клавиши строки. Второе нажатие её убирает.
    pub(super) fn call_line(&mut self, grabbed: Grabbed) {
        if self.line.take().is_none() {
            self.line = Some(Line { grabbed, ..Line::default() });
            // Пока пишут вопрос, модель успеет включиться.
            self.desk.start_model();
            self.front.ask(Wish::Line);
        }
        self.front.repaint();
    }

    pub fn ask_line(&mut self, ask: &str) {
        let Some(mut line) = self.line.take() else { return };
        let ask = ask.trim();
        if !ask.is_empty() {
            let result = match &line.chat {
                Some(chat) => self.desk.send(chat, quick(ask.to_owned())).map(|()| chat.clone()),
                None => self.desk.start("", quick(question(ask, &line.grabbed))),
            };
            match result {
                Ok(chat) => {
                    line.chat = Some(chat);
                    line.text.clear();
                    line.trouble = None;
                }
                Err(e) => line.trouble = Some(format!("{e:#}")),
            }
        }
        self.line = Some(line);
    }

    pub fn line_works(&self) -> bool {
        let chat = self.line.as_ref().and_then(|line| line.chat.as_deref());
        chat.is_some_and(|chat| self.desk.working_on(chat))
    }

    /// Последнее, что ответил помощник в строке.
    pub fn line_answer(&self) -> Option<&ChatMessage> {
        let chat = self.desk.chat(self.line.as_ref()?.chat.as_deref()?)?;
        chat.messages.last().filter(|last| last.role == Role::Assistant)
    }

    pub fn decide_line(&mut self, decision: Decision) {
        if self.line_works() {
            self.desk.decide(decision);
        }
    }

    pub fn stop_line(&mut self) {
        if self.line_works() {
            self.desk.stop("Остановлено");
        }
    }

    pub fn close_line(&mut self) {
        self.line = None;
    }

    /// Ставит ответ на место выделенного.
    pub fn paste_line(&mut self) {
        let Some(text) = self.line_answer().map(|answer| answer.content.trim().to_owned()) else { return };
        let Some(line) = self.line.take() else { return };
        let window = line.grabbed.window;
        self.jobs.start(Kind::Paste, move |_, _| grab::paste(window, &text).map(|()| None));
    }

    /// Продолжает разговор в большом окне.
    pub fn expand_line(&mut self) {
        let Some(line) = self.line.take() else { return };
        match line.chat {
            Some(id) => self.show_chat(&id),
            None => {
                self.new_chat("");
                self.draft.text = question(line.text.trim(), &line.grabbed).trim().to_owned();
            }
        }
        self.place = Some(Place::Chat);
        self.front.ask(Wish::Window);
    }

    pub fn show_chat(&mut self, id: &str) {
        if let Some(at) = self.desk.chats.iter().position(|chat| chat.id == id) {
            let chat = self.desk.chats.remove(at);
            self.open_chat(chat);
        }
    }
}

fn quick(text: String) -> ChatMessage {
    let mut message = ChatMessage::new(Role::User, text);
    message.quick = true;
    message
}
