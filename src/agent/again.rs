use super::{
    Agent, Env, Output, context,
    goal::{About, Ask, Quiz, Stuck},
    recap::line,
    tools::Tool,
};
use crate::{
    browser,
    computer::DesktopAction,
    storage::{ChatThread, ToolCall},
};
use serde_json::{Value, json};

const DEAF: usize = 2;

pub(super) struct Press {
    call: ToolCall,
    title: String,
    said: String,
    done: u64,
    needed: u64,
    refused: usize,
}

impl Press {
    fn same(&self, call: &ToolCall) -> bool {
        (&self.call.name, &self.call.arguments) == (&call.name, &call.arguments)
    }

    pub fn question(&self, chat: &ChatThread) -> Ask {
        let goal = context::asks(&chat.messages, 1_500);
        let Self { title, said, done, .. } = self;
        let brief = json!({"type":"string","maxLength":120});
        Ask {
            text: format!(
                "\n\n[Вопрос приложения. Задача пользователя: «{goal}». Последнее, что ты сделал: {title}. Подряд это сделано уже столько раз: {done}. Что вышло: «{said}». Ты хочешь сделать точно то же самое ещё раз. Ответь JSON. changed: что изменилось после последнего раза, перепиши дословно из «Что вышло». left: что по задаче ещё не сделано, коротко, или слово «ничего». more: сколько ещё раз до конца задачи понадобится это же действие, даже если перед ним нужно сделать другое, 0 — больше не понадобится.]"
            ),
            schema: json!({"type":"object","additionalProperties":false,
                "required":["changed","left","more"],
                "properties":{"changed":brief,"left":brief,
                    "more":{"type":"integer","minimum":0,"maximum":1000}}}),
            longest: 250,
        }
    }
}

impl Agent {
    pub(super) fn asks_again(
        &mut self,
        chat: &mut ChatThread,
        env: &Env,
        call: &ToolCall,
        tool: &Tool,
    ) -> bool {
        let way = &mut self.turn.way;
        way.pressing = presses(tool);
        let over = |press: &Press| press.same(call) && press.done >= press.needed;
        if !way.pressing || !way.press.as_ref().is_some_and(over) {
            return false;
        }
        way.quiz = Some(Quiz::new(About::Again));
        self.generate(chat, env);
        true
    }

    pub(super) fn pressed(
        &mut self,
        call: &ToolCall,
        title: &str,
        said: &str,
        done: bool,
        looked: bool,
    ) -> bool {
        let way = &mut self.turn.way;
        let pressing = std::mem::take(&mut way.pressing);
        if looked && !pressing && way.press.as_ref().is_some_and(|press| press.refused > 0) {
            return false;
        }
        let before = way.press.take().filter(|press| press.same(call));
        if !pressing || !done {
            return false;
        }
        let (again, said) = (before.is_some(), line(said, 400));
        way.press = Some(match before {
            Some(press) => Press { said, done: press.done + 1, refused: 0, ..press },
            None => Press { call: call.clone(), title: title.into(), said, done: 1, needed: 1, refused: 0 },
        });
        again
    }

    pub(super) fn count_again(&mut self, chat: &mut ChatThread, env: &Env, said: &Value) {
        let Some(press) = &mut self.turn.way.press else { return self.next(chat, env) };
        let more = said["more"].as_u64().unwrap_or(1);
        if more > 0 {
            press.needed = press.done + more;
            return self.next(chat, env);
        }
        press.refused += 1;
        let (deaf, done) = (press.refused >= DEAF, press.done);
        let (title, call) = (press.title.clone(), press.call.clone());
        let text = format!(
            "Не выполнялось: по задаче это нужно столько раз: {done}, и это уже сделано. Если сделано всё, о чём просил пользователь, ответь ему. Если нет, делай следующий шаг."
        );
        let same = |next: &ToolCall| (&next.name, &next.arguments) == (&call.name, &call.arguments);
        while self.turn.queue.front().is_some_and(same) {
            self.record(chat, env, &title, Output::text(text.clone()), true);
        }
        (self.turn.doubt, self.turn.smooth) = (true, false);
        match deaf {
            true => self.turn_aside(chat, env, Stuck::Enough(title)),
            false => self.next(chat, env),
        }
    }
}

fn presses(tool: &Tool) -> bool {
    match tool {
        Tool::Browse(request) => request.action.touches(),
        Tool::Desktop(DesktopAction::PressKey { key, .. }) => {
            !browser::Press::parse(key).is_ok_and(|press| press.only_moves())
        }
        Tool::Desktop(action) => {
            matches!(action, DesktopAction::Click { .. } | DesktopAction::TypeText { .. })
        }
        _ => false,
    }
}
