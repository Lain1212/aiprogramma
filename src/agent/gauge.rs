use super::{Env, context};
use crate::{chat::Reply, images, runtime::Ready, storage::ChatThread};
use serde_json::{Value, json};

pub struct Gauge {
    pub(super) ratio: f32,
    pub(super) sent: usize,
    pub speed: f32,
}

impl Default for Gauge {
    fn default() -> Self {
        Self { ratio: 2.2, sent: 0, speed: 0. }
    }
}

impl Gauge {
    pub(super) fn body(
        &mut self,
        chat: &mut ChatThread,
        env: &Env,
        ready: &Ready,
        system: String,
        tools: Vec<Value>,
    ) -> Value {
        let limit = self.room(ready, &system, &tools);
        let mut window = chat.window;
        window.fit(chat, limit);
        chat.window = window;
        self.compose(chat, limit, env, ready, system, tools)
    }

    pub(super) fn room(&self, ready: &Ready, system: &str, tools: &[Value]) -> usize {
        self.chars(ready.ctx - reserve(ready)).saturating_sub(fixed(system, tools)).max(1500)
    }

    pub(super) fn chars(&self, tokens: usize) -> usize {
        (tokens as f32 * self.ratio) as usize
    }

    pub(super) fn compose(
        &mut self,
        chat: &ChatThread,
        limit: usize,
        env: &Env,
        ready: &Ready,
        system: String,
        tools: Vec<Value>,
    ) -> Value {
        let (fixed, reserve) = (fixed(&system, &tools), reserve(ready));
        let mut messages = vec![json!({"role":"system","content":system})];
        messages.extend(chat.window.render(chat, context::longest(limit), &mut |name| {
            let path = env.store.image_path(name).filter(|_| ready.vision)?;
            Some(images::data_url(&std::fs::read(path).ok()?))
        }));
        self.sent = fixed + messages[1..].iter().map(context::measure).sum::<usize>();
        let left = ready.ctx.saturating_sub((self.sent as f32 / self.ratio) as usize + 64);
        json!({
            "messages": messages,
            "tools": tools,
            "stream": true,
            "return_progress": true,
            "cache_prompt": true,
            "max_tokens": left.clamp(reserve, (ready.ctx / 2).max(reserve)),
            "top_k": 20,
        })
    }

    pub(super) fn shrink(&mut self, prompt: usize) {
        let real = self.sent as f32 / prompt.max(1) as f32;
        self.ratio = (real * 0.9).min(self.ratio * 0.8).max(0.3);
    }

    pub(super) fn learn(&mut self, reply: &Reply) {
        if reply.prompt_tokens > 300 {
            self.ratio = (self.sent as f32 / reply.prompt_tokens as f32 * 0.95).clamp(0.3, 6.);
        }
        if reply.tokens_per_second > 0. {
            self.speed = reply.tokens_per_second;
        }
    }
}

fn reserve(ready: &Ready) -> usize {
    (ready.ctx / 4).clamp(1024, 8192)
}

fn fixed(system: &str, tools: &[Value]) -> usize {
    system.chars().count() + context::measure(&json!(tools))
}
