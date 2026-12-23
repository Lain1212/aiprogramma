//! Стол с подставной моделью: что она ответит, решает проверка.
use super::Desk;
use crate::{
    agent::State,
    chat::{Delta, Reply},
    host::{Host, Status},
    runtime::{Event, Outbox, Ready},
    storage::ToolCall,
};
use serde_json::Value;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

const READY: Ready = Ready { ctx: 16384, vision: true, gpu: true, spills: None, pace: None };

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
        let (host, out, asked) = Host::fake(READY);
        desk.agent.host = host;
        desk.settings.model_path = "m.gguf".into();
        let mut bench = Self { desk, out, asked: Box::new(asked) };
        bench.warm();
        bench
    }

    /// Модель заранее читает инструкции, чтобы первый ответ пришёл быстрее. Нужно и после смены настроек.
    pub fn warm(&mut self) {
        self.desk.tick().unwrap();
        assert!(self.request().is_some());
        self.out.send(Event::Done(Ok(Reply::default())));
        self.desk.tick().unwrap();
    }

    /// Модель запускают заново. Готовой она станет после [`Self::wake`].
    pub fn reload(&mut self) {
        let (host, out, asked) = Host::fake(READY);
        self.desk.agent.host = host;
        (self.out, self.asked) = (out, Box::new(asked));
        self.desk.agent.host.status = Status::Loading("Загружаю модель".into(), Some(0.4));
    }

    pub fn wake(&mut self) {
        self.desk.agent.host.status = Status::Ready(READY);
    }

    pub fn reply(&mut self, text: &str) {
        self.out.send(Event::Delta(Delta::Text(text.into())));
        self.out.send(Event::Done(Ok(Reply::default())));
        self.desk.tick().unwrap();
    }

    /// Модель вызывает инструмент, и он выполняется до конца.
    pub fn act(&mut self, name: &str, arguments: Value) {
        let id = uuid::Uuid::new_v4().to_string();
        let call = ToolCall { id, name: name.into(), arguments: arguments.to_string() };
        self.out.send(Event::Done(Ok(Reply { calls: vec![call], ..Reply::default() })));
        self.settle();
    }

    /// Ждёт, пока инструмент закончит.
    pub fn settle(&mut self) {
        let start = Instant::now();
        self.desk.tick().unwrap();
        while matches!(self.desk.agent.state, State::Working(_)) {
            assert!(start.elapsed() < Duration::from_secs(60), "инструмент не закончил");
            std::thread::sleep(Duration::from_millis(5));
            self.desk.tick().unwrap();
        }
    }

    /// О чём сейчас спрашивают модель.
    pub fn request(&self) -> Option<Value> {
        (self.asked)()
    }

    pub fn last_request(&self) -> Value {
        std::iter::from_fn(|| self.request()).last().expect("запрос к модели")
    }

    /// Модель слышала это сообщение последним.
    pub fn heard(&self) -> String {
        let body = self.last_request();
        body["messages"].as_array().unwrap().last().unwrap()["content"].to_string()
    }

    pub fn texts(&self, id: &str) -> Vec<String> {
        self.desk.chat(id).unwrap().messages.iter().map(|m| m.content.clone()).collect()
    }
}
