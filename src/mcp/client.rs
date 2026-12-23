//! Разговор с одним сервером. Новый протокол обходится без знакомства, старый начинается с `initialize`.
use super::{
    config::Config,
    http::{Web, marked, marks},
    stdio::Pipe,
    wire::{self, Fault},
};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::{
    sync::{Arc, atomic::AtomicBool},
    time::{Duration, Instant},
};

const MODERN: &str = "2026-07-28";
const LEGACY: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
/// Первый запуск через npx или uvx сначала скачивает сам сервер.
const START: Duration = Duration::from_secs(180);
/// Старый сервер может молчать на незнакомый вопрос, тогда спрашиваем по-старому.
const PROBE: Duration = Duration::from_secs(5);
const LIST: Duration = Duration::from_secs(30);
const CALL: Duration = Duration::from_secs(300);
const PAGES: usize = 50;
pub const MOST: usize = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Era {
    Modern,
    Legacy,
}

enum Link {
    Pipe(Pipe),
    Web(Web),
}

pub struct Client {
    link: Link,
    pub era: Era,
    last: u64,
}

fn in_time(limit: Duration) -> Instant {
    Instant::now() + limit
}

impl Client {
    /// `known` — протокол, на котором этот сервер говорил в прошлый раз.
    pub fn connect(
        config: &Config,
        known: Option<Era>,
        changed: Arc<AtomicBool>,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        let own = config.url.is_empty();
        let limit = if own { START } else { LIST };
        let until = in_time(limit);
        let mut client = Self::open(config, changed.clone())?;
        let mut met = client.greet(known, until, cancel);
        if own && known.is_none() && matches!(met, Err(Fault::Lost(_))) {
            // Некоторые старые серверы закрываются от незнакомого вопроса.
            client = Self::open(config, changed)?;
            met = client.greet(Some(Era::Legacy), until, cancel);
        }
        match met {
            Ok(()) => Ok(client),
            Err(Fault::Late) => bail!("Сервер не ответил за {} с{}", limit.as_secs(), client.last_words()),
            Err(Fault::Lost(_)) if own => bail!("Сервер не запустился{}", client.last_words()),
            Err(fault) => bail!(explain(&fault)),
        }
    }

    fn open(config: &Config, changed: Arc<AtomicBool>) -> Result<Self> {
        let link = if config.url.is_empty() {
            let pipe = Pipe::open(&mut config.program()?, changed).context("Сервер не запускается")?;
            Link::Pipe(pipe)
        } else {
            Link::Web(Web::open(&config.url, &config.headers, changed)?)
        };
        Ok(Self { link, era: Era::Modern, last: 0 })
    }

    fn greet(&mut self, known: Option<Era>, until: Instant, cancel: &AtomicBool) -> Result<(), Fault> {
        if known == Some(Era::Legacy) {
            return match self.introduce(None, until, cancel) {
                // Сервер могли обновить, и по-старому он больше не понимает.
                Err(Fault::Refused { .. } | Fault::Status(..)) => self.greet(None, until, cancel),
                other => other,
            };
        }
        self.speak(Era::Modern, MODERN);
        let id = self.next();
        let message = wire::request(id, "server/discover", self.dress(json!({})));
        let found = match &mut self.link {
            Link::Web(web) => web.ask(&message, &heading("server/discover"), until, cancel),
            Link::Pipe(pipe) => {
                pipe.send(&message)?;
                pipe.wait(&[id], until.min(in_time(PROBE)), cancel)
            }
        };
        let probe = match (&found, &self.link) {
            (Err(Fault::Late), Link::Pipe(_)) => Some(id),
            _ => None,
        };
        if probe.is_none() && settled(found)? {
            return Ok(());
        }
        self.introduce(probe, until, cancel)
    }

    /// `probe` — номер первого вопроса, если ответа на него ещё не было.
    fn introduce(&mut self, probe: Option<u64>, until: Instant, cancel: &AtomicBool) -> Result<(), Fault> {
        self.speak(Era::Legacy, "");
        let id = self.next();
        let message = wire::request(id, "initialize", wire::hello(LEGACY[0]));
        let reply = match &mut self.link {
            Link::Web(web) => {
                web.forget();
                web.ask(&message, &[], until, cancel)?
            }
            Link::Pipe(pipe) => {
                pipe.send(&message)?;
                let reply = pipe.wait(&[id, probe.unwrap_or(id)], until, cancel)?;
                if reply["id"] == id {
                    reply
                } else if settled(Ok(reply))? {
                    // Новый сервер просто долго запускался.
                    self.speak(Era::Modern, MODERN);
                    return Ok(());
                } else {
                    pipe.wait(&[id], until, cancel)?
                }
            }
        };
        self.accept(reply)
    }

    fn accept(&mut self, reply: Value) -> Result<(), Fault> {
        let hello = wire::outcome(reply)?;
        let version = hello["protocolVersion"].as_str().unwrap_or_default();
        if !LEGACY.contains(&version) {
            let text = format!("незнакомая версия протокола «{}»", crate::text::clip(version, 40));
            return Err(refused(text));
        }
        self.speak(Era::Legacy, version);
        self.tell("notifications/initialized", json!({}));
        Ok(())
    }

    fn speak(&mut self, era: Era, version: &str) {
        self.era = era;
        if let Link::Web(web) = &mut self.link {
            web.version = version.to_owned();
        }
    }

    fn next(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    /// В новом протоколе каждый запрос сам рассказывает, кто его послал.
    fn dress(&self, mut params: Value) -> Value {
        if self.era == Era::Modern {
            params["_meta"] = json!({
                "io.modelcontextprotocol/protocolVersion": MODERN,
                "io.modelcontextprotocol/clientInfo": wire::me(),
                "io.modelcontextprotocol/clientCapabilities": {},
            });
        }
        params
    }

    fn tell(&self, method: &str, params: Value) {
        let message = wire::notice(method, self.dress(params));
        match &self.link {
            Link::Pipe(pipe) => {
                let _ = pipe.send(&message);
            }
            Link::Web(web) => web.tell(&message),
        }
    }

    fn ask(
        &mut self,
        method: &str,
        params: Value,
        marks: &[(String, String)],
        limit: Duration,
        cancel: &AtomicBool,
    ) -> Result<Value, Fault> {
        let id = self.next();
        let until = in_time(limit);
        let message = wire::request(id, method, self.dress(params));
        let modern = self.era == Era::Modern;
        let reply = match &mut self.link {
            Link::Pipe(pipe) => pipe.send(&message).and_then(|()| pipe.wait(&[id], until, cancel)),
            Link::Web(web) if modern => web.ask(&message, &[heading(method).as_slice(), marks].concat(), until, cancel),
            Link::Web(web) => web.ask(&message, &[], until, cancel),
        };
        if matches!(reply, Err(Fault::Stopped | Fault::Late)) && !(modern && matches!(self.link, Link::Web(_))) {
            // По HTTP новому серверу хватает закрытого соединения.
            self.tell("notifications/cancelled", json!({"requestId":id,"reason":"Cancelled by the user"}));
        }
        let result = wire::outcome(reply?)?;
        match result["resultType"].as_str() {
            None | Some("complete") => Ok(result),
            Some("input_required") => {
                Err(refused("ему нужны дополнительные сведения, а приложение такого пока не умеет".into()))
            }
            Some(_) => Err(refused("непонятный ответ".into())),
        }
    }

    /// То же, но забытую сервером сессию начинает заново.
    fn ask_again(
        &mut self,
        method: &str,
        params: Value,
        marks: &[(String, String)],
        limit: Duration,
        cancel: &AtomicBool,
    ) -> Result<Value, Fault> {
        let first = self.ask(method, params.clone(), marks, limit, cancel);
        let forgotten = match &mut self.link {
            Link::Web(web) if matches!(first, Err(Fault::Status(404, _))) => web.forget(),
            _ => false,
        };
        if forgotten {
            self.introduce(None, in_time(LIST), cancel)?;
            return self.ask(method, params, marks, limit, cancel);
        }
        first
    }

    pub fn tools(&mut self, cancel: &AtomicBool) -> Result<Vec<Value>, Fault> {
        let mut found: Vec<Value> = Vec::new();
        let mut params = json!({});
        for _ in 0..PAGES {
            let mut page = self.ask_again("tools/list", params, &[], LIST, cancel)?;
            if let Value::Array(tools) = page["tools"].take() {
                found.extend(tools);
            }
            match page["nextCursor"].as_str().filter(|cursor| !cursor.is_empty()) {
                Some(cursor) if found.len() < MOST => params = json!({"cursor":cursor}),
                _ => break,
            }
        }
        found.retain(|tool| tool["name"].as_str().is_some_and(|name| !name.is_empty()));
        if self.era == Era::Modern && matches!(self.link, Link::Web(_)) {
            found.retain(|tool| marked(&tool["inputSchema"]).is_some());
        }
        found.truncate(MOST);
        Ok(found)
    }

    pub fn call(&mut self, tool: &Value, args: &Value, cancel: &AtomicBool) -> Result<Value, Fault> {
        let name = tool["name"].as_str().unwrap_or_default();
        let marks = marks(name, args, &tool["inputSchema"]);
        self.ask_again("tools/call", json!({"name":name,"arguments":args}), &marks, CALL, cancel)
    }

    pub fn alive(&mut self) -> bool {
        match &mut self.link {
            Link::Pipe(pipe) => pipe.alive(),
            Link::Web(_) => true,
        }
    }

    pub fn words(&self) -> String {
        match &self.link {
            Link::Pipe(pipe) => pipe.words(),
            Link::Web(_) => String::new(),
        }
    }

    pub fn last_words(&self) -> String {
        let words = self.words();
        let skipped = words.lines().count().saturating_sub(12);
        let last: String = words.lines().skip(skipped).map(|line| format!("\n{line}")).collect();
        if last.is_empty() { last } else { format!(". Он написал:{last}") }
    }
}

/// Новый ли это сервер, судя по ответу на первый вопрос. Ложь значит, что говорить надо по-старому.
fn settled(found: Result<Value, Fault>) -> Result<bool, Fault> {
    let has = |list: &Value, version: &str| {
        list.as_array().is_some_and(|all| all.iter().any(|known| known == version))
    };
    match found.and_then(wire::outcome) {
        Ok(result) => Ok(has(&result["supportedVersions"], MODERN)),
        Err(Fault::Refused { code, text, data }) if wire::modern(code) => {
            let old = LEGACY.iter().any(|version| has(&data["supported"], version));
            if old { Ok(false) } else { Err(Fault::Refused { code, text, data }) }
        }
        Err(Fault::Refused { .. } | Fault::Status(..)) => Ok(false),
        Err(fault) => Err(fault),
    }
}

fn refused(text: String) -> Fault {
    Fault::Refused { code: 0, text, data: Value::Null }
}

fn heading(method: &str) -> Vec<(String, String)> {
    vec![("mcp-method".to_owned(), method.to_owned())]
}

/// Причина словами: их прочтут и пользователь, и модель.
pub fn explain(fault: &Fault) -> String {
    let said = |text: &str| if text.is_empty() { String::new() } else { format!(": {text}") };
    match fault {
        Fault::Refused { text, .. } => format!("Сервер ответил ошибкой{}", said(text)),
        Fault::Status(404 | 405, _) => {
            "По этому адресу сервера MCP нет. Проверьте адрес: обычно он кончается на /mcp, старые адреса на /sse не подходят".into()
        }
        Fault::Status(429, _) => "Сервер просит подождать: слишком много запросов".into(),
        Fault::Status(code, text) => format!("Сервер ответил ошибкой {code}{}", said(text)),
        Fault::Locked => {
            "Сервер не пускает без входа. Нужен ключ: впишите его в headers так, как сказано в инструкции сервера. Вход через браузер приложение не умеет".into()
        }
        Fault::Stopped => "Остановлено пользователем".into(),
        Fault::Late => "Сервер слишком долго не отвечает".into(),
        Fault::Lost(why) => why.clone(),
    }
}

/// Нужно ли после такой ошибки запускать сервер заново.
pub fn broken(fault: &Fault) -> bool {
    matches!(fault, Fault::Lost(_) | Fault::Late)
}
