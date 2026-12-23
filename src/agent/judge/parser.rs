//! Отдельный PowerShell, который только разбирает команды. Запускается заранее и живёт, пока нужен.
use super::tree::{Kind, Node};
use crate::platform::{self, Process};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    io::{BufRead, BufReader, Write},
    process::{ChildStdin, Command, Stdio},
    sync::{
        Mutex, MutexGuard, PoisonError,
        mpsc::{self, Receiver},
    },
    thread,
    time::{Duration, Instant},
};

const START: Duration = Duration::from_secs(20);
const WAIT: Duration = Duration::from_secs(5);
const REST: Duration = Duration::from_secs(300);

pub enum Answer {
    Tree(Node),
    /// Ошибка в самой команде, словами PowerShell.
    Broken(String),
    Silent,
}

struct Parser {
    process: Process,
    to: ChildStdin,
    from: Receiver<String>,
    used: Instant,
}

static PARSER: Mutex<Option<Parser>> = Mutex::new(None);

fn slot() -> MutexGuard<'static, Option<Parser>> {
    PARSER.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Запускает разборщик, чтобы первая команда его не ждала.
pub fn warm() {
    if cfg!(windows) {
        thread::spawn(|| {
            let mut slot = slot();
            if slot.is_none() {
                *slot = Parser::start();
            }
        });
    }
}

pub fn parse(text: &str) -> Answer {
    if loads(text) {
        return Answer::Silent;
    }
    let mut slot = slot();
    if slot.as_mut().is_some_and(|parser| !matches!(parser.process.child.try_wait(), Ok(None))) {
        *slot = None;
    }
    if slot.is_none() {
        *slot = Parser::start();
    }
    match slot.as_mut().and_then(|parser| parser.ask(text)) {
        Some(node) if node.is(Kind::Error) => Answer::Broken(node.text),
        Some(node) => Answer::Tree(node),
        None => {
            *slot = None;
            Answer::Silent
        }
    }
}

/// Эти слова подключают чужой код уже при разборе.
fn loads(text: &str) -> bool {
    let text = text.to_lowercase();
    let mut words = text.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty());
    let using = words.any(|word| word == "using") && words.any(|word| ["module", "assembly"].contains(&word));
    let starts = |part: &str| part.trim_start().strip_prefix("configuration").is_some_and(|rest| rest.starts_with(char::is_whitespace));
    using || text.split([';', '\n', '{', '}', '|', '&', '(']).any(starts)
}

impl Parser {
    fn start() -> Option<Self> {
        let mut cmd = Command::new(platform::shell("").get_program());
        // Без InputFormat PowerShell сам забирает строки, которые приходят на вход.
        cmd.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-InputFormat", "None", "-Command"]);
        cmd.arg(include_str!("parser.ps1"));
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut process = Process::spawn(&mut cmd).ok()?;
        let (to, out) = (process.child.stdin.take()?, process.child.stdout.take()?);
        let (tx, from) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        from.recv_timeout(START).ok().filter(|line| line.contains("готов"))?;
        thread::spawn(watch);
        Some(Self { process, to, from, used: Instant::now() })
    }

    fn ask(&mut self, text: &str) -> Option<Node> {
        self.used = Instant::now();
        let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        self.to.write_all((STANDARD.encode(bytes) + "\n").as_bytes()).ok()?;
        self.to.flush().ok()?;
        Node::read(&self.from.recv_timeout(WAIT).ok()?)
    }
}

/// Останавливает разборщик, если он давно не нужен.
fn watch() {
    loop {
        thread::sleep(REST / 5);
        let mut slot = slot();
        if slot.as_ref().is_none_or(|parser| parser.used.elapsed() > REST) {
            *slot = None;
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_loaded_while_parsing_is_refused() {
        for bad in ["using module .\\a.psm1", "<# #> USING  assembly x", "1; Configuration A {}", "{configuration\tA {}}"] {
            assert!(loads(bad), "{bad}");
        }
        for ok in ["dotnet build --configuration Release", "echo 'using it'", "module using", "Get-Content configuration.xml"] {
            assert!(!loads(ok), "{ok}");
        }
    }
}
