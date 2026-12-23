use crate::storage::ToolCall;
use anyhow::{Context, Result, anyhow};
use reqwest::Client;
use serde_json::Value;
use std::cell::Cell;

/// Больше вызовов за один ответ не ждём: столько пишет только модель, которая не может остановиться.
const CALLS: usize = 64;

#[derive(Clone, Debug, PartialEq)]
pub enum Delta {
    Text(String),
    Thinking(String),
    Tool(String),
    Reading(f32),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Finish {
    #[default]
    Stop,
    Length,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reply {
    pub calls: Vec<ToolCall>,
    pub finish: Finish,
    pub prompt_tokens: usize,
    pub cached_tokens: usize,
    pub tokens_per_second: f32,
    pub answer_tokens: usize,
    pub reading: f32,
}

#[derive(Debug, PartialEq)]
pub enum Failure {
    Stopped,
    Overflow { prompt: usize, ctx: usize },
    /// Сервер замолчал на полуслове: исправный так не делает.
    Lost(String),
    Other(String),
}

impl From<anyhow::Error> for Failure {
    fn from(e: anyhow::Error) -> Self {
        Self::Other(format!("{e:#}"))
    }
}

#[derive(Default)]
struct Parser {
    pending: Vec<u8>,
    reply: Reply,
    done: bool,
    full: bool,
    /// Сколько событий пришло. Пока модель пишет вызов инструмента, других признаков жизни нет.
    events: usize,
}

impl Parser {
    fn feed(&mut self, bytes: &[u8], emit: &mut impl FnMut(Delta)) -> Result<(), Failure> {
        self.pending.extend_from_slice(bytes);
        while let Some(end) = self.pending.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=end).collect();
            let line = std::str::from_utf8(&line).context("Повреждён ответ сервера")?.trim();
            if let Some(data) = line.strip_prefix("data:") {
                self.event(data.trim(), emit)?;
            }
        }
        if self.pending.len() > 8 * 1024 * 1024 {
            return Err(anyhow!("Слишком длинный ответ сервера").into());
        }
        Ok(())
    }

    fn event(&mut self, data: &str, emit: &mut impl FnMut(Delta)) -> Result<(), Failure> {
        self.events += 1;
        if self.full {
            return Ok(());
        }
        if data == "[DONE]" {
            self.done = true;
            return Ok(());
        }
        let v: Value = serde_json::from_str(data).context("Повреждён ответ сервера")?;
        if v.get("error").is_some_and(|e| !e.is_null()) {
            return Err(failure(&v, data));
        }
        if let Some(p) = v.get("prompt_progress").filter(|p| p.is_object()) {
            let get = |k: &str| p[k].as_f64().unwrap_or(0.);
            let (total, cache) = (get("total"), get("cache"));
            if total > cache {
                emit(Delta::Reading(((get("processed") - cache) / (total - cache)) as f32));
            }
        }
        if let Some(t) = v.get("timings").filter(|t| t.is_object()) {
            let get = |k: &str| t[k].as_u64().unwrap_or(0) as usize;
            self.reply.cached_tokens = get("cache_n");
            self.reply.prompt_tokens = get("cache_n") + get("prompt_n");
            self.reply.answer_tokens = get("predicted_n");
            let get = |k: &str| t[k].as_f64().unwrap_or(0.) as f32;
            self.reply.tokens_per_second = get("predicted_per_second");
            self.reply.reading = get("prompt_ms") / 1000.;
        }
        let choice = &v["choices"][0];
        let delta = &choice["delta"];
        let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
        if let Some(s) = text(&delta["reasoning_content"]) {
            emit(Delta::Thinking(s));
        }
        if let Some(s) = text(&delta["content"]) {
            emit(Delta::Text(s));
        }
        for part in delta["tool_calls"].as_array().into_iter().flatten() {
            let index = part["index"].as_u64().unwrap_or(0) as usize;
            if index >= CALLS {
                (self.full, self.done) = (true, true);
                return Ok(());
            }
            while self.reply.calls.len() <= index {
                self.reply.calls.push(ToolCall::default());
            }
            let call = &mut self.reply.calls[index];
            if let Some(id) = text(&part["id"]) {
                call.id = id;
            }
            if let Some(name) = text(&part["function"]["name"]) {
                call.name = name;
                emit(Delta::Tool(call.name.clone()));
            }
            if let Some(args) = part["function"]["arguments"].as_str() {
                call.arguments.push_str(args);
            }
        }
        if let Some(reason) = choice["finish_reason"].as_str() {
            self.done = true;
            if reason == "length" {
                self.reply.finish = Finish::Length;
            }
        }
        Ok(())
    }

    fn finish(mut self) -> Result<Reply, Failure> {
        if !self.done {
            return Err(Failure::Lost("Сервер оборвал ответ".into()));
        }
        for (i, call) in self.reply.calls.iter_mut().enumerate() {
            if call.id.is_empty() {
                call.id = format!("call-{}-{i}", uuid::Uuid::new_v4().simple());
            }
        }
        if self.reply.finish == Finish::Length {
            // Оборвался только последний вызов. Сервер мог закрыть в нём кавычки, и он выглядел бы целым.
            self.reply.calls.pop();
        }
        Ok(self.reply)
    }
}

fn failure(body: &Value, raw: &str) -> Failure {
    let e = &body["error"];
    if e["type"] == "exceed_context_size_error" {
        return Failure::Overflow {
            prompt: e["n_prompt_tokens"].as_u64().unwrap_or(0) as usize,
            ctx: e["n_ctx"].as_u64().unwrap_or(0) as usize,
        };
    }
    let text = e["message"].as_str().unwrap_or(raw);
    Failure::Other(format!("llama.cpp: {}", crate::text::clip(text, 600)))
}

pub async fn stream(
    client: &Client,
    base: &str,
    body: &Value,
    heard: &Cell<bool>,
    mut emit: impl FnMut(Delta),
) -> Result<Reply, Failure> {
    let mut res = client
        .post(format!("{base}/v1/chat/completions"))
        .json(body)
        .send()
        .await
        .map_err(|e| Failure::Lost(format!("Нет ответа от llama-server: {e}")))?;
    if !res.status().is_success() {
        let status = res.status();
        let raw = res.text().await.unwrap_or_default();
        let body = serde_json::from_str(&raw).unwrap_or_default();
        return Err(match failure(&body, &raw) {
            Failure::Other(text) => Failure::Other(format!("{text} (HTTP {})", status.as_u16())),
            other => other,
        });
    }
    let mut parser = Parser::default();
    // Читаем до закрытия потока: статистика приходит вместе с последним событием.
    while !parser.full {
        match res.chunk().await {
            Ok(Some(bytes)) => {
                let before = parser.events;
                parser.feed(&bytes, &mut emit)?;
                heard.set(heard.get() || parser.events > before);
            }
            Ok(None) => break,
            Err(_) if parser.done => break,
            Err(_) => return Err(Failure::Lost("Соединение с llama-server оборвалось".into())),
        }
    }
    parser.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(body: &str) -> (Result<Reply, Failure>, Vec<Delta>) {
        let mut parser = Parser::default();
        let mut deltas = Vec::new();
        for b in body.as_bytes() {
            if let Err(e) = parser.feed(&[*b], &mut |d| deltas.push(d)) {
                return (Err(e), deltas);
            }
        }
        (parser.finish(), deltas)
    }

    #[test]
    fn splits_text_thinking_and_statistics() {
        let (reply, deltas) = run(concat!(
            ": ping\r\n\r\n",
            "data: {\"choices\":[],\"prompt_progress\":{\"total\":300,\"cache\":100,\"processed\":200}}\n\n",
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"думаю\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"Привет 🐈\"}}]}\r\n\r\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}],\"timings\":{\"cache_n\":90,\"prompt_n\":10,\"prompt_ms\":2500.0,\"predicted_n\":7,\"predicted_per_second\":12.5}}\n\n",
            "data: [DONE]\n\n",
        ));
        assert_eq!(
            deltas,
            [
                Delta::Reading(0.5),
                Delta::Thinking("думаю".into()),
                Delta::Text("Привет 🐈".into())
            ]
        );
        let reply = reply.unwrap();
        assert_eq!((reply.prompt_tokens, reply.cached_tokens), (100, 90));
        assert_eq!((reply.tokens_per_second, reply.reading, reply.answer_tokens), (12.5, 2.5, 7));
    }

    #[test]
    fn assembles_tool_calls_from_fragments() {
        let (reply, deltas) = run(concat!(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"a\",\"function\":{\"name\":\"read_file\",\"arguments\":\"{\\\"pa\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"th\\\":1}\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
        ));
        assert_eq!(deltas, [Delta::Tool("read_file".into())]);
        assert_eq!(
            reply.unwrap().calls,
            [ToolCall { id: "a".into(), name: "read_file".into(), arguments: "{\"path\":1}".into() }]
        );
    }

    fn asked(count: usize) -> String {
        let call = |i: usize| {
            let call = json!({"index":i,"id":i.to_string(),"function":{"name":"x","arguments":"{}"}});
            format!("data: {}\n\n", json!({"choices":[{"delta":{"tool_calls":[call]}}]}))
        };
        (0..count).map(call).collect()
    }

    fn end(reason: &str) -> String {
        format!("data: {}\n\n", json!({"choices":[{"delta":{},"finish_reason":reason}]}))
    }

    #[test]
    fn many_calls_are_not_an_error_and_an_endless_answer_is_stopped() {
        let calls = |body: String| run(&body).0.unwrap();
        assert_eq!(calls(asked(22) + &end("tool_calls")).calls.len(), 22);
        for endless in [asked(CALLS + 30), asked(CALLS + 1) + &end("length")] {
            let reply = calls(endless);
            assert_eq!((reply.calls.len(), reply.finish), (CALLS, Finish::Stop));
            assert_eq!(reply.calls[CALLS - 1].arguments, "{}");
        }
    }

    #[test]
    fn a_cut_answer_loses_only_the_last_call() {
        let reply = run(&(asked(3) + &end("length"))).0.unwrap();
        assert_eq!((reply.calls.len(), reply.finish), (2, Finish::Length));
    }

    #[test]
    fn unfinished_calls_never_run_and_broken_streams_are_errors() {
        let call = "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"a\",\"function\":{\"name\":\"x\",\"arguments\":\"{\"}}]}}]}\n\n";
        let (cut, _) = run(&format!(
            "{call}data: {{\"choices\":[{{\"delta\":{{}},\"finish_reason\":\"length\"}}]}}\n\n"
        ));
        let cut = cut.unwrap();
        assert!(cut.calls.is_empty() && cut.finish == Finish::Length);
        assert!(matches!(run(call).0, Err(Failure::Lost(_))));
        assert!(matches!(run("data: {\"choices\":\n\n").0, Err(Failure::Other(_))));
        assert_eq!(
            run("data: {\"error\":{\"type\":\"exceed_context_size_error\",\"n_prompt_tokens\":9000,\"n_ctx\":8192}}\n\n").0,
            Err(Failure::Overflow { prompt: 9000, ctx: 8192 })
        );
    }
}
