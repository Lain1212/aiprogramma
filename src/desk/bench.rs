//! Стол с подставной моделью: что она ответит, решает проверка.
use super::Desk;
use crate::{
    chat::{Delta, Reply},
    host::Host,
    runtime::{Event, Outbox, Ready},
};
use serde_json::Value;
use std::sync::Arc;

pub struct Bench {
    pub desk: Desk,
    pub out: Outbox,
    /// Что спросили у модели. Пока это живо, она считается работающей.
    pub asked: Box<dyn Fn() -> Option<Value>>,
}

impl Bench {
    pub fn new() -> Self {
        let root = std::env::temp_dir().join(format!("Стол {}", uuid::Uuid::new_v4()));
        let (mut desk, broken) = Desk::open(root, Arc::new(|| ())).unwrap();
        assert_eq!(broken, 0);
        let ready = Ready { ctx: 16384, vision: true, gpu: true, spills: None, pace: None };
        let (host, out, asked) = Host::fake(ready);
        desk.agent.host = host;
        desk.settings.model_path = "m.gguf".into();
        // Сначала модель читает инструкции, чтобы первый ответ пришёл быстрее.
        desk.tick().unwrap();
        assert!(asked().is_some());
        out.send(Event::Done(Ok(Reply::default())));
        desk.tick().unwrap();
        Self { desk, out, asked: Box::new(asked) }
    }

    pub fn reply(&mut self, text: &str) {
        self.out.send(Event::Delta(Delta::Text(text.into())));
        self.out.send(Event::Done(Ok(Reply::default())));
        self.desk.tick().unwrap();
    }

    /// О чём сейчас спрашивают модель.
    pub fn request(&self) -> Option<Value> {
        (self.asked)()
    }

    /// Модель слышала это сообщение последним.
    pub fn heard(&self) -> String {
        let bodies = std::iter::from_fn(|| (self.asked)());
        let body = bodies.last().expect("запрос к модели");
        body["messages"].as_array().unwrap().last().unwrap()["content"].to_string()
    }

    pub fn texts(&self, id: &str) -> Vec<String> {
        self.desk.chat(id).unwrap().messages.iter().map(|m| m.content.clone()).collect()
    }
}
