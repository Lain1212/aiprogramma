//! Сервер по адресу: Streamable HTTP. На каждый запрос он отвечает либо сразу, либо потоком событий.
use super::wire::{self, Fault, LIST_CHANGED};
use anyhow::{Context, Result, anyhow};
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::{
    Client, RequestBuilder, Response, Url,
    header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue},
    redirect::Policy,
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    net::IpAddr,
    pin::pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    runtime::{Builder, Runtime},
    time::timeout,
};

const LONGEST: usize = 32 * 1024 * 1024;
const TICK: Duration = Duration::from_millis(50);
const QUICK: Duration = Duration::from_secs(5);
const SESSION: &str = "mcp-session-id";
const VERSION: &str = "mcp-protocol-version";

pub struct Web {
    runtime: Runtime,
    client: Client,
    url: Url,
    session: Option<String>,
    /// Версия протокола, о которой договорились.
    pub version: String,
    changed: Arc<AtomicBool>,
}

impl Web {
    pub fn open(url: &str, own: &BTreeMap<String, String>, changed: Arc<AtomicBool>) -> Result<Self> {
        let url = Url::parse(url).context("Адрес сервера записан с ошибкой")?;
        let mut headers = HeaderMap::new();
        for (name, value) in own {
            let mut value = HeaderValue::from_str(value.trim())
                .map_err(|_| anyhow!("В заголовке {name} не ключ: в нём бывают только латинские буквы, цифры и знаки"))?;
            let name = HeaderName::from_bytes(name.trim().as_bytes())
                .map_err(|_| anyhow!("Название заголовка {name} записано с ошибкой"))?;
            value.set_sensitive(true);
            headers.insert(name, value);
        }
        // Ключи из заголовков нельзя отдавать другому сайту, на который сервер мог бы перенаправить.
        let policy = Policy::custom(|next| {
            let same = next.previous().first().is_some_and(|from| from.origin() == next.url().origin());
            if same && next.previous().len() < 5 { next.follow() } else { next.stop() }
        });
        let mut client = Client::builder()
            .user_agent("LocalPC-Agent")
            .default_headers(headers)
            .redirect(policy)
            .connect_timeout(Duration::from_secs(10))
            // Между вызовами соединения никто не обслуживает, старое могло уже закрыться.
            .pool_max_idle_per_host(0);
        if local(&url) {
            client = client.no_proxy();
        }
        Ok(Self {
            runtime: Builder::new_current_thread().enable_all().build()?,
            client: client.build()?,
            url,
            session: None,
            version: String::new(),
            changed,
        })
    }

    pub fn ask(
        &mut self,
        message: &Value,
        marks: &[(String, String)],
        until: Instant,
        cancel: &AtomicBool,
    ) -> Result<Value, Fault> {
        let (reply, session) = self.runtime.block_on(async {
            let mut work = pin!(self.exchange(message, marks));
            loop {
                if cancel.load(Ordering::Acquire) {
                    return Err(Fault::Stopped);
                }
                if Instant::now() >= until {
                    return Err(Fault::Late);
                }
                if let Ok(done) = timeout(TICK, &mut work).await {
                    return done;
                }
            }
        })?;
        self.session = session.or(self.session.take());
        Ok(reply)
    }

    /// Уведомление: ответа на него не бывает, а неудача ничему не мешает.
    pub fn tell(&self, message: &Value) {
        let _ = self.runtime.block_on(async { timeout(QUICK, self.post(message, &[]).send()).await });
    }

    pub fn forget(&mut self) -> bool {
        self.session.take().is_some()
    }

    fn post(&self, message: &Value, marks: &[(String, String)]) -> RequestBuilder {
        let mut request = self.named(self.client.post(self.url.clone()));
        for (name, value) in marks {
            request = request.header(name, value);
        }
        request
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json, text/event-stream")
            .body(message.to_string())
    }

    fn named(&self, mut request: RequestBuilder) -> RequestBuilder {
        if !self.version.is_empty() {
            request = request.header(VERSION, &self.version);
        }
        if let Some(session) = &self.session {
            request = request.header(SESSION, session);
        }
        request
    }

    async fn exchange(
        &self,
        message: &Value,
        marks: &[(String, String)],
    ) -> Result<(Value, Option<String>), Fault> {
        let mut response = self.post(message, marks).send().await.map_err(|e| self.broken(&e))?;
        let said = |name: &str| response.headers().get(name).and_then(|value| value.to_str().ok());
        let session = said(SESSION).map(str::to_owned);
        let stream = said("content-type").is_some_and(|kind| kind.starts_with("text/event-stream"));
        let status = response.status();
        if matches!(status.as_u16(), 401 | 403 | 407) {
            return Err(Fault::Locked);
        }
        if stream && status.is_success() {
            return Ok((self.listen(&mut response, &message["id"]).await?, session));
        }
        let mut body = Vec::new();
        while let Some(piece) = response.chunk().await.map_err(|e| self.broken(&e))? {
            body.extend_from_slice(&piece);
            if body.len() > LONGEST {
                return Err(Fault::Lost("Слишком большой ответ".into()));
            }
        }
        let reply = serde_json::from_slice::<Value>(&body).ok();
        let spoken = reply.as_ref().is_some_and(|reply| reply["error"].is_object());
        match reply {
            Some(reply) if status.is_success() && reply.is_object() => Ok((reply, session)),
            // Новые серверы объясняют отказ в теле, по нему и узнаётся их протокол.
            Some(reply) if spoken => match wire::outcome(reply) {
                Err(Fault::Refused { text, code, .. }) if !wire::modern(code) => {
                    Err(Fault::Status(status.as_u16(), text))
                }
                other => other.map(|reply| (reply, session)),
            },
            _ if status.is_success() => {
                Err(Fault::Lost("По этому адресу отвечает не сервер MCP. Проверьте адрес, часто он кончается на /mcp".into()))
            }
            _ => Err(Fault::Status(status.as_u16(), String::new())),
        }
    }

    async fn listen(&self, response: &mut Response, id: &Value) -> Result<Value, Fault> {
        let mut events = Events::default();
        while let Some(piece) = response.chunk().await.map_err(|e| self.broken(&e))? {
            for data in events.feed(&piece) {
                let Ok(message) = serde_json::from_str::<Value>(&data) else { continue };
                if let Some(refusal) = wire::refusal(&message) {
                    let _ = timeout(QUICK, self.post(&refusal, &[]).send()).await;
                } else if message["method"] == LIST_CHANGED {
                    self.changed.store(true, Ordering::Release);
                } else if message["id"] == *id {
                    return Ok(message);
                }
            }
            if events.size() > LONGEST {
                return Err(Fault::Lost("Слишком большой ответ".into()));
            }
        }
        Err(Fault::Lost("Сервер оборвал ответ на середине".into()))
    }

    fn broken(&self, error: &reqwest::Error) -> Fault {
        let host = self.url.host_str().unwrap_or_default();
        let port = self.url.port().map(|port| format!(":{port}")).unwrap_or_default();
        Fault::Lost(if !error.is_connect() && !error.is_timeout() {
            "Соединение с сервером прервалось".into()
        } else if local(&self.url) {
            format!("По адресу {host}{port} никто не отвечает. Запустите программу, которой принадлежит этот сервер")
        } else {
            format!("Нет связи с {host}{port}. Проверьте адрес и интернет")
        })
    }
}

impl Drop for Web {
    fn drop(&mut self) {
        if self.session.is_some() {
            let bye = self.named(self.client.delete(self.url.clone()));
            let _ = self.runtime.block_on(async { timeout(QUICK, bye.send()).await });
        }
    }
}

fn local(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']);
    host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Поток событий: каждое кончается пустой строкой, данные лежат в строках `data:`.
#[derive(Default)]
struct Events {
    rest: Vec<u8>,
    data: String,
}

impl Events {
    fn feed(&mut self, piece: &[u8]) -> Vec<String> {
        let mut from = self.rest.len();
        self.rest.extend_from_slice(piece);
        let (mut found, mut start) = (Vec::new(), 0);
        while let Some(at) = self.rest[from..].iter().position(|byte| *byte == b'\n') {
            let line = String::from_utf8_lossy(&self.rest[start..from + at]);
            let line = line.trim_end_matches('\r');
            if line.is_empty() && !self.data.is_empty() {
                found.push(std::mem::take(&mut self.data));
            } else if let Some(text) = line.strip_prefix("data:") {
                if !self.data.is_empty() {
                    self.data.push('\n');
                }
                self.data.push_str(text.strip_prefix(' ').unwrap_or(text));
            }
            from += at + 1;
            start = from;
        }
        self.rest.drain(..start);
        found
    }

    fn size(&self) -> usize {
        self.rest.len() + self.data.len()
    }
}

/// Поля, которые сервер просил повторить в заголовках. `None`, если просьба составлена неверно.
pub fn marked(schema: &Value) -> Option<Vec<(String, Vec<String>)>> {
    let mut found = Vec::new();
    gather(&schema["properties"], &mut Vec::new(), &mut found)?;
    let mut names: Vec<_> = found.iter().map(|(name, _)| name.to_lowercase()).collect();
    names.sort();
    names.dedup();
    let everywhere = schema.to_string().matches("\"x-mcp-header\":").count();
    (names.len() == found.len() && everywhere == found.len()).then_some(found)
}

fn gather(fields: &Value, path: &mut Vec<String>, found: &mut Vec<(String, Vec<String>)>) -> Option<()> {
    for (name, field) in fields.as_object().into_iter().flatten() {
        path.push(name.clone());
        if let Some(mark) = field.get("x-mcp-header") {
            let mark = mark.as_str().filter(|mark| HeaderName::from_bytes(mark.as_bytes()).is_ok())?;
            matches!(field["type"].as_str(), Some("string" | "integer" | "boolean")).then_some(())?;
            found.push((mark.to_owned(), path.clone()));
        }
        gather(&field["properties"], path, found)?;
        path.pop();
    }
    Some(())
}

pub fn marks(tool: &str, args: &Value, schema: &Value) -> Vec<(String, String)> {
    let mut all = vec![("mcp-name".to_owned(), safe(tool))];
    for (name, path) in marked(schema).unwrap_or_default() {
        let text = match path.iter().try_fold(args, |value, step| value.get(step)) {
            Some(Value::String(text)) => text.clone(),
            Some(value @ (Value::Number(_) | Value::Bool(_))) => value.to_string(),
            _ => continue,
        };
        all.push((format!("mcp-param-{name}"), safe(&text)));
    }
    all
}

fn safe(text: &str) -> String {
    let plain = text.bytes().all(|byte| matches!(byte, b' '..=b'~')) && text.trim() == text;
    if plain && !(text.starts_with("=?base64?") && text.ends_with("?=")) {
        return text.to_owned();
    }
    format!("=?base64?{}?=", STANDARD.encode(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn events_come_in_any_pieces() {
        let stream = ": привет\r\nid: 1\r\nevent: message\r\ndata: {\"a\":\r\ndata: \"я\"}\r\n\r\ndata:\r\n\r\ndata: 2\n\n";
        for size in [1, 2, 7, 1000] {
            let mut events = Events::default();
            let found: Vec<_> = stream.as_bytes().chunks(size).flat_map(|piece| events.feed(piece)).collect();
            assert_eq!(found, ["{\"a\":\n\"я\"}", "2"], "{size}");
            assert_eq!(events.size(), 0);
        }
    }

    #[test]
    fn marked_fields_are_repeated_in_headers() {
        let schema = json!({"properties":{"region":{"type":"string","x-mcp-header":"Region"},
            "at":{"type":"object","properties":{"zone":{"type":"integer","x-mcp-header":"Zone"}}},
            "no":{"type":"boolean","x-mcp-header":"No"}}});
        let args = json!({"region":"Привет","at":{"zone":5}});
        let marks = marks("run", &args, &schema);
        let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(marks, [pair("mcp-name", "run"), pair("mcp-param-Zone", "5"), pair("mcp-param-Region", "=?base64?0J/RgNC40LLQtdGC?=")]);
        for bad in [
            json!({"properties":{"a":{"type":"number","x-mcp-header":"A"}}}),
            json!({"properties":{"a":{"type":"string","x-mcp-header":"A b"}}}),
            json!({"properties":{"a":{"type":"string","x-mcp-header":"A"},"b":{"type":"string","x-mcp-header":"a"}}}),
            json!({"properties":{"a":{"type":"array","items":{"type":"string","x-mcp-header":"A"}}}}),
        ] {
            assert_eq!(marked(&bad), None, "{bad}");
        }
        assert_eq!(marked(&json!({"type":"object"})), Some(Vec::new()));
        assert_eq!((safe("us-west1").as_str(), safe(" a ").as_str()), ("us-west1", "=?base64?IGEg?="));
    }

    #[test]
    fn a_wrong_header_is_named() {
        for (name, value) in [("X Key", "a"), ("Authorization", "Bearer ваш_ключ")] {
            let own = BTreeMap::from([(name.to_owned(), value.to_owned())]);
            let error = Web::open("http://localhost:1/mcp", &own, Arc::default()).err().unwrap().to_string();
            assert!(error.contains(name) && !error.contains(value), "{error}");
        }
    }
}
