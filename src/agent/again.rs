//! То же самое нажатие ещё раз. Иногда так и надо: «нажми плюс пять раз». А иногда маленькая модель
//! залипает и кладёт в корзину шестьдесят пачек. Решает она сама, но отвечая на прямой вопрос.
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

/// После стольких отказов подряд слова не помогают, нужен поворот.
const DEAF: usize = 2;

/// Последнее удачное нажатие и сколько раз его сделали подряд.
pub(super) struct Press {
    call: ToolCall,
    title: String,
    said: String,
    done: u64,
    /// Столько раз подряд это нужно по задаче, как сказала модель.
    needed: u64,
    refused: usize,
}

impl Press {
    fn same(&self, call: &ToolCall) -> bool {
        (&self.call.name, &self.call.arguments) == (&call.name, &call.arguments)
    }

    /// Про прошлое нажатие модель читает в самом вопросе: из переписки оно могло уйти вместе с новым.
    pub fn question(&self, chat: &ChatThread) -> Ask {
        let goal = context::asks(&chat.messages, 1_500);
        let Self { title, said, done, .. } = self;
        let more = done + 1;
        Ask {
            text: format!(
                "\n\n[Вопрос приложения. Задача пользователя: «{goal}». Последнее, что ты сделал: {title}. Подряд это сделано уже столько раз: {done}. Что вышло: «{said}». Ты хочешь сделать точно то же самое ещё раз. Ответь JSON. changed: что изменилось после последнего раза, коротко. times: сколько всего раз подряд это нужно по задаче, вместе с уже сделанными. Если больше не нужно, напиши {done}. Если открылся следующий шаг и на нём нужна такая же кнопка, напиши {more}.]"
            ),
            schema: json!({"type":"object","additionalProperties":false,"required":["changed","times"],
                "properties":{"changed":{"type":"string","maxLength":120},
                    "times":{"type":"integer","minimum":1,"maximum":1000}}}),
            longest: 150,
        }
    }
}

impl Agent {
    /// Спрашивает модель, нужно ли то же нажатие ещё раз. `false` — его можно делать.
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

    /// Запоминает нажатие, если оно удалось и страница осталась той же. После другого действия счёт
    /// начинается заново. `true` — это повтор, который нужен по задаче.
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
        // После отказа модель часто осматривается и жмёт то же самое снова.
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

    /// Модель ответила, сколько раз это нужно.
    pub(super) fn count_again(&mut self, chat: &mut ChatThread, env: &Env, said: &Value) {
        let Some(press) = &mut self.turn.way.press else { return self.next(chat, env) };
        // Ответа не разобрать, значит, верим тому, что она решила раньше.
        let times = said["times"].as_u64().unwrap_or(press.done + 1);
        if times > press.done {
            press.needed = times;
            return self.next(chat, env);
        }
        press.refused += 1;
        let (deaf, title, call) = (press.refused >= DEAF, press.title.clone(), press.call.clone());
        let text = format!(
            "Не выполнялось: по задаче это нужно столько раз: {times}, и это уже сделано. Если сделано всё, о чём просил пользователь, ответь ему. Если нет, делай следующий шаг."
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

/// Клик, ввод или клавиша. Прокрутку и стрелки повторяют, чтобы смотреть дальше, про них не спрашивают.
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
