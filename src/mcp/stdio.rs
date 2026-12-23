//! Сервер, который запущен на этом компьютере и разговаривает через ввод и вывод.
use super::wire::{self, Fault, LIST_CHANGED};
use crate::platform::Process;
use anyhow::{Context, Result};
use serde_json::Value;
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};

const LONGEST: usize = 32 * 1024 * 1024;
const TICK: Duration = Duration::from_millis(50);
const FAREWELL: Duration = Duration::from_secs(2);
const LINES: usize = 40;

pub struct Pipe {
    process: Process,
    out: Option<Arc<Sender<String>>>,
    replies: Receiver<Value>,
    words: Arc<Mutex<VecDeque<String>>>,
}

impl Pipe {
    pub fn open(command: &mut Command, changed: Arc<AtomicBool>) -> Result<Self> {
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut process = Process::spawn(command)?;
        let mut input = process.child.stdin.take().context("Нет канала ввода")?;
        let mut output = BufReader::new(process.child.stdout.take().context("Нет канала вывода")?);
        let errors = BufReader::new(process.child.stderr.take().context("Нет канала ошибок")?);
        let (out, lines) = mpsc::channel::<String>();
        thread::spawn(move || {
            while let Ok(line) = lines.recv() {
                if writeln!(input, "{line}").and_then(|()| input.flush()).is_err() {
                    break;
                }
            }
        });
        let out = Arc::new(out);
        let answer = Arc::downgrade(&out);
        let (tx, replies) = mpsc::channel();
        thread::spawn(move || {
            while let Ok(Some(line)) = wire::line(&mut output, LONGEST) {
                // Посторонние строки в выводе встречаются часто, разговору они не мешают.
                let Ok(message) = serde_json::from_slice::<Value>(&line) else { continue };
                if let Some(refusal) = wire::refusal(&message) {
                    if let Some(out) = answer.upgrade() {
                        let _ = out.send(refusal.to_string());
                    }
                } else if message["method"] == LIST_CHANGED {
                    changed.store(true, Ordering::Release);
                } else if message.get("id").is_some() && tx.send(message).is_err() {
                    break;
                }
            }
        });
        let words = Arc::<Mutex<VecDeque<String>>>::default();
        let heard = words.clone();
        thread::spawn(move || {
            for line in errors.split(b'\n').map_while(Result::ok) {
                let line = String::from_utf8_lossy(&line);
                let Ok(mut words) = heard.lock() else { break };
                words.push_back(crate::text::clip(line.trim_end(), 300));
                if words.len() > LINES {
                    words.pop_front();
                }
            }
        });
        Ok(Self { process, out: Some(out), replies, words })
    }

    pub fn send(&self, message: &Value) -> Result<(), Fault> {
        let sent = self.out.as_ref().map(|out| out.send(message.to_string()));
        if matches!(sent, Some(Ok(()))) { Ok(()) } else { Err(self.lost()) }
    }

    pub fn wait(&mut self, ids: &[u64], until: Instant, cancel: &AtomicBool) -> Result<Value, Fault> {
        let mut gone = false;
        loop {
            if cancel.load(Ordering::Acquire) {
                return Err(Fault::Stopped);
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Fault::Late);
            }
            match self.replies.recv_timeout(left.min(TICK)) {
                Ok(reply) if reply["id"].as_u64().is_some_and(|id| ids.contains(&id)) => return Ok(reply),
                Ok(_) => (),
                // Потомки сервера могут держать его вывод открытым и после его конца.
                Err(RecvTimeoutError::Timeout) if gone => return Err(self.lost()),
                Err(RecvTimeoutError::Timeout) => gone = !self.alive(),
                Err(RecvTimeoutError::Disconnected) => return Err(self.lost()),
            }
        }
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.process.child.try_wait(), Ok(None))
    }

    /// Что сервер писал в поток ошибок.
    pub fn words(&self) -> String {
        self.words.lock().map(|words| words.iter().cloned().collect::<Vec<_>>().join("\n")).unwrap_or_default()
    }

    fn lost(&self) -> Fault {
        // Последние слова сервера приходят чуть позже, чем закрывается его вывод.
        thread::sleep(TICK * 4);
        Fault::Lost("Сервер закрылся".into())
    }
}

impl Drop for Pipe {
    /// Закрытый ввод велит серверу закончить самому. Кто не послушался, того останавливаем вместе с потомками.
    fn drop(&mut self) {
        self.out = None;
        let deadline = Instant::now() + FAREWELL;
        while self.alive() && Instant::now() < deadline {
            thread::sleep(TICK);
        }
        self.process.kill_tree();
    }
}
