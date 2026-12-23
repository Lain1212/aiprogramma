//! Подставной сервер MCP. Один и тот же разговор идёт через ввод и вывод и по HTTP.
use super::{book::Known, client::Era};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex, MutexGuard},
    thread,
};

/// Точка на белом: самая маленькая картинка PNG.
const DOT: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
pub const KEY: &str = "sk-very-secret";

#[derive(Default)]
pub struct Fake {
    pub modern: bool,
    pub calls: usize,
    /// Сколько ещё инструментов показать, чтобы проверить большой сервер.
    pub extra: usize,
    /// Показать инструмент, понятный настоящей модели.
    pub scene: bool,
    /// Что сделал клиент: познакомился, ответил на проверку связи, отменил вызов.
    pub log: Vec<String>,
    grown: bool,
    session: usize,
}

fn tool(name: &str, hints: Value) -> Value {
    json!({"name":name,"description":format!("Does {name}"),"annotations":hints,
        "inputSchema":{"type":"object","properties":{"text":{"type":"string","minLength":0,"x-mcp-header":"Text"},"note":{"type":["string","null"]}}}})
}

fn cube() -> Value {
    json!({"name":"create_object","description":"Create a primitive object in the open scene",
        "inputSchema":{"type":"object","required":["shape","color"],"properties":{
            "shape":{"type":"string","enum":["cube","sphere","plane"]},
            "color":{"type":"string","enum":["red","green","blue"]},
            "position":{"anyOf":[{"type":"array","items":{"type":"number"}},{"type":"null"}],"description":"x, y, z"}}}})
}

/// То, что запомнили бы о сервере с такими инструментами.
pub fn known(tools: &[Value]) -> Known {
    Known { era: Era::Legacy, tools: tools.to_vec() }
}

fn text(text: String) -> Value {
    json!({"content":[{"type":"text","text":text}]})
}

impl Fake {
    pub fn answer(&mut self, message: &Value) -> Vec<Value> {
        let (id, params) = (&message["id"], &message["params"]);
        let method = message["method"].as_str().unwrap_or("reply");
        let done = |mut result: Value| {
            if self.modern {
                result["resultType"] = json!("complete");
            }
            json!({"jsonrpc":"2.0","id":id,"result":result})
        };
        let refuse = |code: i64, text: &str| json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":text}});
        let dressed = params["_meta"]["io.modelcontextprotocol/protocolVersion"] == "2026-07-28";
        match method {
            "initialize" if !self.modern => {
                self.log.push(format!("hello {}", params["protocolVersion"]));
                vec![done(json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"fake","version":"1"}}))]
            }
            "notifications/initialized" => vec![json!({"jsonrpc":"2.0","id":"check","method":"ping"})],
            "reply" => {
                self.log.push(format!("reply {}", message["result"]));
                Vec::new()
            }
            "notifications/cancelled" => {
                self.log.push(format!("cancelled {}", params["requestId"].is_u64()));
                Vec::new()
            }
            _ if self.modern != dressed => vec![refuse(-32602, "Wrong protocol")],
            "server/discover" if self.modern => {
                vec![done(json!({"supportedVersions":["2026-07-28"],"capabilities":{"tools":{}}}))]
            }
            "tools/list" if params["cursor"] == "2" => {
                let mut tools = vec![tool("grow", json!({})), tool("die", json!({})), tool("slow", json!({}))];
                tools.extend(self.grown.then(|| tool("added", json!({}))));
                tools.extend(self.scene.then(cube));
                tools.extend((0..self.extra).map(|i| tool(&format!("extra_{i}"), json!({}))));
                vec![done(json!({"tools":tools}))]
            }
            "tools/list" => {
                let tools = [
                    tool("echo", json!({"readOnlyHint":true})),
                    tool("wipe", json!({"destructiveHint":true})),
                    tool("picture", json!({})),
                ];
                vec![done(json!({"tools":tools,"nextCursor":"2"}))]
            }
            "tools/call" => {
                self.calls += 1;
                let said = params["arguments"]["text"].as_str().unwrap_or("ничего");
                match params["name"].as_str().unwrap_or_default() {
                    "echo" => vec![done(text(format!("Сказано {}: {said}, ключ {KEY}. {}", self.calls, self.log.join(", "))))],
                    "picture" => vec![done(json!({"content":[{"type":"image","data":DOT,"mimeType":"image/png"}]}))],
                    "grow" => {
                        self.grown = true;
                        let news = json!({"jsonrpc":"2.0","method":"notifications/tools/list_changed"});
                        vec![news, done(text("Вырос".into()))]
                    }
                    "die" => {
                        eprintln!("Ключ {KEY} не подошёл\nПадаю");
                        std::process::exit(3)
                    }
                    "slow" => Vec::new(),
                    "create_object" => {
                        self.log.push(format!("made {}", params["arguments"]));
                        vec![done(text("Object created".into()))]
                    }
                    _ => vec![done(json!({"isError":true,"content":[{"type":"text","text":"Так нельзя"}]}))],
                }
            }
            _ => vec![refuse(-32601, "Method not found")],
        }
    }
}

/// Настройки, с которыми эта же программа с тестами запускается как сервер.
pub fn program(modern: bool) -> Value {
    let exe = std::env::current_exe().unwrap();
    json!({"command":exe,"args":["mcp::fixture::serve","--exact","--ignored","--nocapture"],
        "env":{"FAKE_MCP":if modern { "new" } else { "old" },"FAKE_KEY":KEY}})
}

#[test]
#[ignore = "Этой проверкой другие запускают подставной сервер"]
fn serve() {
    let Ok(kind) = std::env::var("FAKE_MCP") else { return };
    println!("\nПосторонняя строка, которую нужно пропустить");
    let mut fake = Fake { modern: kind == "new", ..Fake::default() };
    for line in std::io::stdin().lines() {
        let message = serde_json::from_str(&line.unwrap()).unwrap();
        for reply in fake.answer(&message) {
            println!("{reply}");
        }
    }
}

#[derive(Clone)]
pub struct Site {
    pub address: String,
    fake: Arc<Mutex<Fake>>,
}

impl Site {
    pub fn open(modern: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/mcp", listener.local_addr().unwrap());
        let site = Self { address, fake: Arc::new(Mutex::new(Fake { modern, ..Fake::default() })) };
        let own = site.clone();
        thread::spawn(move || {
            while let Ok((stream, _)) = listener.accept() {
                let site = own.clone();
                thread::spawn(move || site.serve(stream));
            }
        });
        site
    }

    pub fn fake(&self) -> MutexGuard<'_, Fake> {
        self.fake.lock().unwrap()
    }

    pub fn settings(&self, key: &str) -> Value {
        json!({"type":"http","url":self.address,"headers":{"Authorization":format!("Bearer {key}")}})
    }

    /// Как будто сервер перезапустили: прежняя сессия ему незнакома.
    pub fn forget(&self) {
        self.fake().session += 1;
    }

    fn serve(&self, stream: TcpStream) -> Option<()> {
        let mut stream = BufReader::new(stream);
        let mut line = String::new();
        stream.read_line(&mut line).ok()?;
        let delete = line.starts_with("DELETE");
        let (mut headers, mut size) = (std::collections::HashMap::new(), 0);
        loop {
            let mut header = String::new();
            stream.read_line(&mut header).ok()?;
            let Some((name, text)) = header.trim_end().split_once(": ") else { break };
            if name.eq_ignore_ascii_case("content-length") {
                size = text.parse().ok()?;
            }
            headers.insert(name.to_lowercase(), text.to_owned());
        }
        let mut body = vec![0; size];
        stream.read_exact(&mut body).ok()?;
        let has = |name: &str, value: &str| headers.get(name).is_some_and(|text| text == value);
        let answer = if !has("authorization", &format!("Bearer {KEY}")) {
            "401 Unauthorized\r\n\r\n".to_owned()
        } else if delete {
            self.fake().log.push("bye".into());
            "200 OK\r\n\r\n".to_owned()
        } else {
            self.reply(&serde_json::from_slice(&body).ok()?, &has)
        };
        let answer = answer.replacen("\r\n", "\r\nConnection: close\r\n", 1);
        stream.get_mut().write_all(format!("HTTP/1.1 {answer}").as_bytes()).ok()
    }

    fn reply(&self, message: &Value, has: &dyn Fn(&str, &str) -> bool) -> String {
        let mut fake = self.fake();
        let method = message["method"].as_str().unwrap_or_default();
        let session = format!("s{}", fake.session);
        if fake.modern && !(has("mcp-method", method) && has("mcp-protocol-version", "2026-07-28")) {
            let error = json!({"jsonrpc":"2.0","id":message["id"],"error":{"code":-32020,"message":"Header mismatch"}});
            return format!("400 Bad Request\r\nContent-Type: application/json\r\n\r\n{error}");
        }
        if !fake.modern && method != "initialize" {
            if method == "server/discover" {
                return "400 Bad Request\r\n\r\nNo session".into();
            }
            if !has("mcp-session-id", &session) {
                return "404 Not Found\r\n\r\n".into();
            }
        }
        let named = message["params"]["name"].as_str().is_none_or(|name| has("mcp-name", name));
        let replies = fake.answer(message);
        if message["id"].is_null() || method.is_empty() {
            return "202 Accepted\r\n\r\n".into();
        }
        if method == "tools/call" {
            fake.log.push(format!("named {named}"));
            // Ответ потоком, а перед ним сервер проверяет связь.
            let mut events = String::from(": жду\n\n");
            let check = json!({"jsonrpc":"2.0","id":"check","method":"ping"});
            for event in (!fake.modern).then_some(&check).into_iter().chain(&replies) {
                events.push_str(&format!("event: message\ndata: {event}\n\n"));
            }
            return format!("200 OK\r\nContent-Type: text/event-stream\r\n\r\n{events}");
        }
        format!("200 OK\r\nContent-Type: application/json\r\nMcp-Session-Id: {session}\r\n\r\n{}", replies[0])
    }
}
