use anyhow::{Context, Result, anyhow, bail};
use reqwest::{Client, Response};
use serde::Serialize;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::time::timeout;

#[derive(Clone, Serialize, Debug)]
pub struct ApiMessage {
    pub role: String,
    pub content: String,
}

#[derive(Default)]
struct Stream {
    pending: Vec<u8>,
    data: String,
    visible: bool,
    reasoning: bool,
    finished: bool,
    truncated: bool,
}
impl Stream {
    fn dispatch(&mut self, emit: &mut impl FnMut(String)) -> Result<()> {
        let data = std::mem::take(&mut self.data);
        if data.trim().is_empty() {
            return Ok(());
        }
        if data.trim() == "[DONE]" {
            self.finished = true;
            return Ok(());
        }
        let v: Value = serde_json::from_str(&data).context("Повреждено событие SSE")?;
        if let Some(e) = v.get("error").filter(|e| !e.is_null()) {
            bail!("llama.cpp: {}", e.get("message").unwrap_or(e))
        }
        let choice = &v["choices"][0];
        let delta = &choice["delta"];
        if delta["reasoning_content"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
        {
            self.reasoning = true
        }
        if let Some(token) = delta["content"]
            .as_str()
            .or_else(|| choice["message"]["content"].as_str())
            .or_else(|| choice["text"].as_str())
        {
            if !token.trim().is_empty() {
                self.visible = true
            }
            if !token.is_empty() {
                emit(token.to_owned())
            }
        }
        if let Some(reason) = choice["finish_reason"].as_str() {
            self.truncated = reason == "length";
            self.finished = true;
        }
        Ok(())
    }
    fn feed(&mut self, bytes: &[u8], emit: &mut impl FnMut(String)) -> Result<()> {
        self.pending.extend_from_slice(bytes);
        while let Some(i) = self.pending.iter().position(|b| *b == b'\n') {
            let raw = self.pending.drain(..=i).collect::<Vec<_>>();
            let line = std::str::from_utf8(&raw)?.trim_end_matches(['\n', '\r']);
            if line.is_empty() {
                self.dispatch(emit)?
            } else if let Some(s) = line.strip_prefix("data:") {
                if !self.data.is_empty() {
                    if serde_json::from_str::<Value>(&self.data).is_ok() {
                        self.dispatch(emit)?
                    } else {
                        self.data.push('\n')
                    }
                }
                self.data.push_str(s.trim_start());
                if self.data.trim() == "[DONE]" {
                    self.dispatch(emit)?
                }
            }
            if self.finished {
                break;
            }
        }
        if self.pending.len() + self.data.len() > 4 * 1024 * 1024 {
            bail!("Событие SSE слишком велико")
        }
        Ok(())
    }
    fn finish(mut self, emit: &mut impl FnMut(String)) -> Result<()> {
        if !self.finished {
            self.feed(b"\n\n", emit)?
        }
        if !self.finished {
            bail!("Сервер закрыл поток до завершения ответа")
        }
        if self.truncated {
            bail!(
                "Ответ достиг лимита генерации токенов. Увеличьте контекст или попросите модель продолжить."
            );
        }
        if !self.visible {
            if self.reasoning {
                bail!("Модель вернула только рассуждения. Увеличьте контекст.")
            }
            bail!("Модель завершила запрос без текста")
        }
        Ok(())
    }
}
async fn checked(mut res: Response) -> Result<Response> {
    if res.status().is_success() {
        return Ok(res);
    }
    let code = res.status();
    let mut body = Vec::new();
    while body.len() < 8192 {
        match timeout(Duration::from_secs(5), res.chunk()).await {
            Ok(Ok(Some(chunk))) => body.extend_from_slice(&chunk),
            _ => break,
        }
    }
    let text = String::from_utf8_lossy(&body);
    let obj = serde_json::from_str::<Value>(&text).unwrap_or_default();
    let why = obj["error"]["message"].as_str().unwrap_or(&text);
    bail!("HTTP {code}: {}", why.chars().take(700).collect::<String>())
}
async fn count(client: &Client, base: &str, msgs: &[ApiMessage]) -> Result<usize> {
    let template = client
        .post(format!("{base}/apply-template"))
        .json(&json!({"messages":msgs,"chat_template_kwargs":{"enable_thinking":false}}))
        .send()
        .await?;
    let rendered: Value = checked(template).await?.json().await?;
    let prompt = rendered["prompt"].as_str().context("Нет шаблона")?;
    let res = client
        .post(format!("{base}/tokenize"))
        .json(&json!({"content":prompt,"parse_special":true,"add_special":true}))
        .send()
        .await?;
    let tokens: Value = checked(res).await?.json().await?;
    Ok(tokens["tokens"].as_array().context("Нет токенов")?.len())
}
fn approximate_token_count(messages: &[ApiMessage]) -> usize {
    messages
        .iter()
        .map(|message| (message.content.chars().count() + 1) / 2 + 8)
        .sum()
}

fn compact_system_prompt(prompt: &str) -> Option<String> {
    const MEMORY_MARKER: &str = "\n\n--- ПАМЯТЬ ---";
    if let Some(index) = prompt.find(MEMORY_MARKER) {
        return Some(format!(
            "{}\n\n[Память временно опущена: приоритет отдан текущей задаче и инструкциям инструментов.]",
            &prompt[..index]
        ));
    }
    if prompt.chars().count() > 4_000 && !prompt.contains("[Computer Use]") {
        return Some(prompt.chars().take(4_000).collect());
    }
    None
}

pub async fn stream(
    client: &Client,
    base: &str,
    ctx: usize,
    messages: &[ApiMessage],
    image: Option<&[u8]>,
    mut emit: impl FnMut(String),
) -> Result<()> {
    let mut msgs = messages.to_vec();
    if msgs.len() < 2 {
        bail!("Нет сообщения для отправки")
    }
    // Keep pixels in memory and only attach them to this one observation.
    // Never send image URLs or base64 into history, /tokenize or the journal.
    let reserve = if let Some(bytes) = image {
        let (w, h) = image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()?
            .into_dimensions()?;
        (w as usize).div_ceil(28) * (h as usize).div_ceil(28) + 100
    } else {
        0
    };
    let used = loop {
        let n = match timeout(Duration::from_secs(10), count(client, base, &msgs)).await {
            Ok(Ok(n)) => n,
            // Conservative local fallback: roughly two Unicode characters per token.
            // Counting every character as a token rejects perfectly valid long agent notes.
            _ => approximate_token_count(&msgs),
        };
        if n + 160 + reserve <= ctx {
            break n + reserve;
        }
        if msgs.len() > 3 {
            // Keep the system prompt, the original task, and the newest message.
            // Remove the oldest intermediate assistant/tool-result pair first.
            if msgs[2].role == "assistant"
                && msgs.len() >= 5
                && !msgs.last().unwrap().content.starts_with("[Результат]")
            {
                msgs.drain(1..3);
            } else {
                // Preserve role alternation required by strict GGUF templates.
                msgs[2].content = "Запрашиваю результат.".into();
                if msgs[3].content.chars().count() > 700 {
                    let length = msgs[3].content.chars().count();
                    msgs[3].content = msgs[3]
                        .content
                        .chars()
                        .take(length * 2 / 3)
                        .collect::<String>()
                        + "\n[Сокращено. Уточни поиск.]";
                } else if let Some(compact) = compact_system_prompt(&msgs[0].content) {
                    msgs[0].content = compact;
                } else {
                    bail!(
                        "Для результата инструмента нужен больший контекст, сейчас {ctx} токенов."
                    );
                }
            }
        } else if let Some(compact) = compact_system_prompt(&msgs[0].content) {
            // Preserve tool instructions and trim optional long-term memory first.
            msgs[0].content = compact;
        } else if msgs.len() == 3
            && msgs[2].content.starts_with("[Результат]")
            && msgs[2].content.chars().count() > 700
        {
            // Observation first. Drop older notes before the target, snapshot and goal.
            let len = msgs[2].content.chars().count();
            msgs[2].content = msgs[2]
                .content
                .chars()
                .take(len * 2 / 3)
                .collect::<String>()
                + "\n[Сокращено. Уточни поиск.]";
        } else {
            bail!(
                "Сообщение не помещается в контекст {ctx}. Сократите запрос или увеличьте контекст."
            )
        }
    };
    let desktop = msgs[0].content.contains("[Computer Use]");
    let mut body = json!({"model":"local-model","messages":msgs,"stream":true,"temperature":if desktop {0.1} else {0.65},
        "max_tokens":(ctx-used-32).min(8192),"chat_template_kwargs":{"enable_thinking":false}});
    if let Some(bytes) = image {
        use base64::Engine;
        let url = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        );
        let i = msgs.len() - 1;
        body["messages"][i]["content"] = json!([{"type":"text","text":msgs[i].content},{"type":"image_url","image_url":{"url":url}}]);
    }
    let response = client
        .post(format!("{base}/v1/chat/completions"))
        .json(&body)
        .send()
        .await
        .context("Нет ответа от llama-server")?;
    let mut res = checked(response).await?;
    let mut state = Stream::default();
    while !state.finished {
        match res.chunk().await {
            Ok(Some(bytes)) => state.feed(&bytes, &mut emit)?,
            Ok(None) => break,
            Err(_) => {
                return Err(anyhow!(
                    "Оборван HTTP-поток llama-server. Проверьте память и журнал."
                ));
            }
        }
    }
    state.finish(&mut emit)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn approximate_token_count_does_not_count_each_character_as_a_token() {
        let messages = [ApiMessage {
            role: "user".into(),
            content: "я".repeat(200),
        }];
        assert_eq!(approximate_token_count(&messages), 108);
    }

    #[test]
    fn compact_system_prompt_preserves_instructions_and_drops_memory_first() {
        let prompt = "tool rules\n\n--- ПАМЯТЬ ---\n".to_owned()
            + &"x".repeat(9_000)
            + "\n--- КОНЕЦ ПАМЯТИ ---";
        let compact = compact_system_prompt(&prompt).unwrap();
        assert!(compact.starts_with("tool rules"));
        assert!(!compact.contains(&"x".repeat(100)));
        assert!(compact.contains("инструкциям инструментов"));
    }

    #[test]
    fn compact_system_prompt_leaves_short_prompt_unchanged() {
        assert!(compact_system_prompt("short prompt").is_none());
    }

    #[test]
    fn split_utf8_and_keepalive() -> Result<()> {
        let body = ": ping\r\n\r\ndata: {\"choices\":[{\"delta\":{\"reasoning_content\":\"скрыто\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"Привет 🐈\"}}]}\r\n\r\ndata: [DONE]";
        let mut s = Stream::default();
        let mut text = String::new();
        let mut out = |t: String| text.push_str(&t);
        for b in body.as_bytes() {
            s.feed(&[*b], &mut out)?;
        }
        s.finish(&mut out)?;
        assert_eq!(text, "Привет 🐈");
        Ok(())
    }
    #[test]
    fn truncated_and_empty_are_errors() {
        for data in [
            "data: [DONE]\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n",
            "data: {\"choices\":",
            "data: {\"error\":{\"message\":\"cancelled\"}}\n\n",
        ] {
            let mut s = Stream::default();
            assert!(
                s.feed(data.as_bytes(), &mut |_| {})
                    .and_then(|_| s.finish(&mut |_| {}))
                    .is_err()
            );
        }
    }
    #[test]
    fn length_finish_reason_is_reported_as_truncated() -> Result<()> {
        let mut s = Stream::default();
        s.feed(
            br#"data: {"choices":[{"delta":{"content":"partial"},"finish_reason":"length"}]}

"#,
            &mut |_| {},
        )?;
        let error = s.finish(&mut |_| {}).unwrap_err().to_string();
        assert!(error.contains("лимита генерации"), "{error}");
        Ok(())
    }

    #[test]
    fn final_event_without_done() -> Result<()> {
        let mut s = Stream::default();
        s.feed(b"data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\n",&mut |_|{})?;
        s.finish(&mut |_| {})
    }

    fn mock(response: &'static [u8]) -> String {
        use std::{
            io::{Read, Write},
            net::TcpListener,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut socket, _) = listener.accept().unwrap();
                let mut buf = [0; 8192];
                let _ = socket.read(&mut buf);
                socket.write_all(response).unwrap();
            }
        });
        format!("http://{addr}")
    }
    #[test]
    fn http_body_and_chunk_disconnect() {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
            let client=Client::builder().no_proxy().build().unwrap();
            let msgs=[ApiMessage{role:"system".into(),content:"ok".into()},ApiMessage{role:"user".into(),content:"test".into()}];
            let base=mock(b"HTTP/1.1 503 Busy\r\nConnection: close\r\n\r\n{\"error\":{\"message\":\"slot unavailable\"}}");
            let e=stream(&client,&base,512,&msgs,None,|_|{}).await.unwrap_err().to_string();
            assert!(e.contains("503")&&e.contains("slot unavailable"),"{e}");
            let base=mock(b"HTTP/1.1 200 OK\r\nConnection: close\r\nTransfer-Encoding: chunked\r\n\r\n80\r\ndata: {");
            let e=stream(&client,&base,512,&msgs,None,|_|{}).await.unwrap_err().to_string();
            assert!(e.contains("Оборван"),"{e}");
        })
    }
}
