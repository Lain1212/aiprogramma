use super::{
    Agent, Env, State, config, context, names,
    prompt::{Key, Setup, instructions},
    tools::{self, Access},
};
use crate::{
    chat::{Delta, Failure, Finish, Reply},
    pointer,
    runtime::Ready,
    storage::{ChatMessage, ChatThread, Level, Mode, Role},
};
use serde_json::{Value, json};
use std::time::Instant;

const MAX_STEPS: usize = 100;
pub(super) const STEP_THOUGHTS: usize = 200;
const DOUBT_THOUGHTS: usize = 500;
const LEAST_THOUGHTS: usize = 150;
pub(super) const LEAST_STEP: usize = 60;
const SLOW_PACE: f32 = 8.;

/// Разговор с моделью: что ей отправить и что делать с ответом.
impl Agent {
    pub(super) fn append(&mut self, chat: &mut ChatThread, delta: Delta) {
        let State::Thinking { reading, tool } = &mut self.state else { return };
        let Some(last) = chat.messages.last_mut().filter(|m| m.role == Role::Assistant) else {
            return;
        };
        match delta {
            Delta::Reading(part) => *reading = Some(part),
            Delta::Text(text) => {
                *reading = None;
                let text = if last.content.is_empty() { text.trim_start() } else { &text };
                last.content.push_str(text);
            }
            Delta::Thinking(text) => {
                *reading = None;
                last.thinking.push_str(&text);
                let start = self.turn.thinking.get_or_insert_with(Instant::now);
                last.thought = start.elapsed().as_secs_f32().max(0.1);
            }
            Delta::Tool(name) => {
                *reading = None;
                *tool = Some(name);
            }
        }
    }

    pub(super) fn generate(&mut self, chat: &mut ChatThread, env: &Env) {
        let Some(ready) = self.host.ready().cloned() else {
            if !self.host.running() {
                self.host.start(config(env.settings));
            }
            if let crate::host::Status::Failed(e) = &self.host.status {
                let error = e.clone();
                return self.finish(chat, Some(error));
            }
            self.state = State::Waiting;
            return;
        };
        self.turn.steps += 1;
        if self.turn.steps > MAX_STEPS {
            let note = format!("Сделано {MAX_STEPS} шагов. Напишите «продолжай», если нужно ещё.");
            return self.finish(chat, Some(note));
        }
        self.warm(env);
        let body = self.request(chat, env, &ready);
        chat.push(ChatMessage::new(Role::Assistant, ""));
        self.turn.thinking = None;
        self.state = State::Thinking { reading: None, tool: None };
        pointer::think(true);
        if let Err(e) = self.host.ask(body) {
            self.finish(chat, Some(format!("{e:#}")));
        }
    }

    pub(super) fn warm(&mut self, env: &Env) {
        let setup = Setup::of(env);
        if self.warmed.as_ref() == Some(&setup) {
            return;
        }
        if let Some(ready) = self.host.ready().cloned() {
            self.warmed = Some(setup);
            let mut chat = ChatThread::blank();
            chat.push(ChatMessage::new(Role::User, "."));
            let mut body = self.request(&mut chat, env, &ready);
            body["max_tokens"] = json!(1);
            self.host.warm(body);
        }
    }

    fn request(&mut self, chat: &mut ChatThread, env: &Env, ready: &Ready) -> Value {
        let settings = env.settings;
        let system = self.system(chat, env, ready.vision);
        let mut tools = tools::schemas(&Access::of(settings), env.skills);
        if settings.mode != Mode::Chat {
            tools.extend(self.offer.schemas());
        }
        let mut body = self.body(chat, env, ready, system, tools);
        let (temperature, top_p) = match settings.fantasy {
            Level::Low => (0.3, 0.9),
            Level::Usual => (0.6, 0.95),
            Level::High => (1., 0.95),
        };
        body["temperature"] = json!(temperature);
        body["top_p"] = json!(top_p);
        let doubt = std::mem::take(&mut self.turn.doubt);
        body["chat_template_kwargs"] = json!({"enable_thinking": settings.think || doubt});
        if self.turn.last {
            body["tool_choice"] = json!("none");
        }
        if doubt && !settings.think {
            body["thinking_budget_tokens"] = json!(DOUBT_THOUGHTS);
        } else if settings.think {
            let answer = body["max_tokens"].as_u64().unwrap_or(0) as usize;
            let (budget, step) = match settings.depth {
                Level::Low => ((answer / 2).min(600), STEP_THOUGHTS / 2),
                Level::Usual => (answer / 2, STEP_THOUGHTS),
                Level::High => (answer * 3 / 4, STEP_THOUGHTS * 8),
            };
            let budget = if self.turn.smooth { budget.min(step) } else { budget };
            let bearable = self.bearable(settings.depth, ready).unwrap_or(budget);
            body["thinking_budget_tokens"] = json!(budget.min(bearable));
        }
        body
    }

    /// Сколько токенов раздумий не заставят ждать. Медленный компьютер думает короче, а не дольше.
    pub(super) fn bearable(&self, depth: Level, ready: &Ready) -> Option<usize> {
        let slow = !ready.gpu || ready.spills.is_some();
        let pace = Some(self.speed).filter(|speed| *speed > 0.).or(ready.pace);
        let pace = pace.or(slow.then_some(SLOW_PACE))?;
        let seconds = match (depth, self.turn.steps) {
            (Level::High, _) => return None,
            (Level::Low, _) if self.turn.smooth => 3.,
            (Level::Usual, _) if self.turn.smooth => 5.,
            (Level::Low, 0..=1) => 15.,
            (Level::Low, _) => 8.,
            (Level::Usual, 0..=1) => 60.,
            (Level::Usual, _) => 20.,
        };
        let least = if self.turn.smooth { LEAST_STEP } else { LEAST_THOUGHTS };
        Some(((pace * seconds) as usize).max(least))
    }

    pub(super) fn body(
        &mut self,
        chat: &mut ChatThread,
        env: &Env,
        ready: &Ready,
        system: String,
        tools: Vec<Value>,
    ) -> Value {
        let fixed = system.chars().count() + context::measure(&json!(tools));
        let reserve = (ready.ctx / 4).clamp(1024, 8192);
        let room = ((ready.ctx - reserve) as f32 * self.ratio) as usize;
        let limit = room.saturating_sub(fixed).max(1500);
        let mut window = chat.window;
        window.fit(chat, limit);
        chat.window = window;
        let mut messages = vec![json!({"role":"system","content":system})];
        messages.extend(window.render(chat, limit * 2 / 3, &mut |name| {
            let path = env.store.image_path(name).filter(|_| ready.vision)?;
            Some(crate::images::data_url(&std::fs::read(path).ok()?))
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

    fn system(&mut self, chat: &ChatThread, env: &Env, vision: bool) -> String {
        let key = Key { chat: chat.id.clone(), vision, setup: Setup::of(env) };
        if let Some((_, text)) = self.system.as_ref().filter(|(k, _)| *k == key) {
            return text.clone();
        }
        let text = instructions(&key.setup, vision, &env.store.read_memory());
        self.system = Some((key, text.clone()));
        text
    }

    pub(super) fn answered(&mut self, chat: &mut ChatThread, env: &Env, result: Result<Reply, Failure>) {
        if !matches!(self.state, State::Thinking { .. }) {
            return;
        }
        let mut reply = match result {
            Ok(reply) => reply,
            Err(Failure::Overflow { prompt, .. }) if self.turn.overflow < 4 => {
                self.turn.overflow += 1;
                chat.messages.pop();
                self.shrink(prompt);
                return self.generate(chat, env);
            }
            Err(Failure::Overflow { .. }) => {
                let note = "Сообщение не помещается в память модели. Сократите его или увеличьте контекст в настройках.";
                return self.finish(chat, Some(note.into()));
            }
            Err(Failure::Stopped) => return self.finish(chat, None),
            Err(Failure::Other(error)) => return self.finish(chat, Some(error)),
        };
        self.learn(&reply);
        for call in &mut reply.calls {
            if let Some(fixed) = names::restore(&chat.messages, &call.arguments) {
                call.arguments = fixed;
            }
        }
        let Some(last) = chat.messages.last_mut() else { return };
        if self.turn.last {
            reply.calls.clear();
            let end = last.content.find("<tool_call>").unwrap_or(last.content.len());
            last.content.truncate(end);
            if last.content.trim().is_empty() {
                let note = "Помощник ходил по кругу и остановлен. Уточните задачу или выберите модель сильнее.";
                return self.finish(chat, Some(note.into()));
            }
        }
        last.content.truncate(last.content.trim_end().len());
        if !reply.calls.is_empty() {
            last.calls = reply.calls.clone();
            self.turn.queue = reply.calls.into();
            self.turn.halt = None;
            self.turn.skipped = false;
            return self.next(chat, env);
        }
        last.took = self.turn.started.map_or(0., |start| start.elapsed().as_secs_f32());
        last.speed = reply.tokens_per_second;
        if reply.finish == Finish::Length {
            let note = "Ответ не поместился целиком. Напишите «продолжай».";
            return self.finish(chat, Some(note.into()));
        }
        if last.content.is_empty() {
            if !self.turn.blank {
                self.turn.blank = true;
                chat.messages.pop();
                return self.generate(chat, env);
            }
            return self.finish(chat, Some("Модель вернула пустой ответ. Попробуйте ещё раз.".into()));
        }
        self.finish(chat, None);
    }
}
