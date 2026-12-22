use anyhow::{Context, Result, anyhow, ensure};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::Duration,
};

const LARGEST: u64 = 64 * 1024 * 1024;
const CLOSED: &str = "Окно браузера закрыто. Следующий вызов откроет его заново";

pub struct Pipe {
    tx: Sender<Vec<u8>>,
    rx: Receiver<Value>,
    last: u64,
}

impl Pipe {
    pub fn new(
        mut input: impl Write + Send + 'static,
        output: impl Read + Send + 'static,
    ) -> Result<Self> {
        let (tx, frames) = mpsc::channel::<Vec<u8>>();
        let (messages, rx) = mpsc::channel();
        thread::Builder::new().name("browser-send".into()).spawn(move || {
            while let Ok(frame) = frames.recv()
                && input.write_all(&frame).is_ok()
            {}
        })?;
        let mut output = BufReader::new(output);
        thread::Builder::new().name("browser-recv".into()).spawn(move || {
            while let Ok(message) = read(&mut output)
                && messages.send(message).is_ok()
            {}
        })?;
        Ok(Self { tx, rx, last: 0 })
    }

    pub fn send(&mut self, tab: &str, method: &str, params: Value) -> Result<u64> {
        self.last += 1;
        let mut message = json!({"id":self.last,"method":method,"params":params});
        if !tab.is_empty() {
            message["sessionId"] = json!(tab);
        }
        let mut frame = serde_json::to_vec(&message)?;
        frame.push(0);
        self.tx.send(frame).map_err(|_| anyhow!(CLOSED))?;
        Ok(self.last)
    }

    pub fn next(&self, wait: Duration) -> Result<Option<Value>> {
        match self.rx.recv_timeout(wait) {
            Ok(message) => Ok(Some(message)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err(anyhow!(CLOSED)),
        }
    }
}

fn read(output: &mut impl BufRead) -> Result<Value> {
    let mut frame = Vec::new();
    output.take(LARGEST).read_until(0, &mut frame)?;
    ensure!(frame.pop() == Some(0), "Браузер оборвал связь");
    serde_json::from_slice(&frame).context("Непонятный ответ браузера")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_separated_by_zero_bytes() {
        let (mut theirs, input) = std::io::pipe().unwrap();
        let (output, mut answers) = std::io::pipe().unwrap();
        let mut pipe = Pipe::new(input, output).unwrap();
        assert_eq!(pipe.send("", "Browser.getVersion", json!({})).unwrap(), 1);
        assert_eq!(pipe.send("A1", "Page.enable", json!({"x":"я"})).unwrap(), 2);
        let mut reader = BufReader::new(&mut theirs);
        assert_eq!(read(&mut reader).unwrap()["sessionId"], Value::Null);
        let second = read(&mut reader).unwrap();
        assert_eq!((&second["sessionId"], &second["params"]["x"]), (&json!("A1"), &json!("я")));
        answers.write_all(b"{\"id\":1}\0{\"id\"").unwrap();
        let wait = Duration::from_secs(5);
        assert_eq!(pipe.next(wait).unwrap().unwrap()["id"], 1);
        assert!(pipe.next(Duration::from_millis(20)).unwrap().is_none());
        answers.write_all(b":2}\0{\"id\":3").unwrap();
        assert_eq!(pipe.next(wait).unwrap().unwrap()["id"], 2);
        drop(answers);
        assert_eq!(pipe.next(wait).unwrap_err().to_string(), CLOSED);
    }
}
