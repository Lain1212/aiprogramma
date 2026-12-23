//! Помощник идёт к цели, пока она не достигнута: меняет способ, если застрял, и сверяется с просьбой
//! перед концом.
use super::{
    Agent, Env, State, Turn, again, context,
    policy::Places,
    recap::{acts, failures, line, plan},
    strangers,
};
use crate::{
    chat::{Delta, Failure, Reply},
    pointer,
    runtime::Ready,
    storage::{Aside, ChatMessage, ChatThread, Outcome, Planned, Role, ToolResult, Window},
};
use serde_json::{Value, json};
use std::collections::HashSet;

/// Столько поворотов подряд без толку, и помощник честно говорит, что мешает.
const TURNS: usize = 3;
/// После стольких удачных шагов прошлые помехи уже не в счёт.
const STEADY: usize = 8;
/// С этого числа действий задача считается длинной.
const LONG: usize = 6;
/// Сколько раз подряд можно продолжить ответ, который не поместился.
const PARTS: usize = 6;
const REPEATS: usize = 5;
const ERRORS: usize = 5;
const SLIPS: usize = 4;
/// Столько действий подряд без единого нового результата — это уже топтание на месте.
const IDLE: usize = 10;
/// Сколько раз модель может поспешить с концом, ничего между этим не поменяв.
const HASTE: usize = 5;

/// На чём помощник застрял.
pub(super) enum Stuck {
    Error(String),
    Repeat(String),
    Circle,
    Slips,
    /// Модель раз за разом идёт туда, куда ей нельзя.
    Shut,
    Silence,
    /// Нажатие уже сделано столько раз, сколько нужно, а модель жмёт дальше.
    Enough(String),
}

impl Stuck {
    /// Одна и та же помеха узнаётся по этой строке.
    fn why(&self) -> String {
        match self {
            Self::Error(text) => format!("мешает одна и та же ошибка: {}", line(text, 200)),
            Self::Repeat(title) => {
                format!("действие «{}» раз за разом даёт одно и то же", line(title, 120))
            }
            Self::Circle => "последние шаги не дали ничего нового".into(),
            Self::Slips => "вызовы инструментов раз за разом с ошибками".into(),
            Self::Shut => "ты обращаешься туда, куда помощнику нельзя. Обходить запрет не нужно".into(),
            Self::Silence => "вместо ответа пришла пустота".into(),
            Self::Enough(title) => {
                format!("действие «{}» уже сделано, повторять его не нужно", line(title, 120))
            }
        }
    }

    fn told(&self) -> &'static str {
        match self {
            Self::Error(_) => "Мешает одна и та же ошибка. Пробую другой способ",
            Self::Repeat(_) => "Это действие ничего не меняет. Пробую другой способ",
            Self::Circle => "Нового так не узнать. Пробую другой способ",
            Self::Slips => "Модель путается в вызовах. Пробую другой способ",
            Self::Shut => "Туда помощнику нельзя",
            Self::Silence => "Модель промолчала. Спрашиваю иначе",
            Self::Enough(_) => "Это уже сделано. Иду дальше",
        }
    }
}

/// Короткий вопрос модели от самого приложения. В переписку он не попадает.
pub(super) struct Quiz {
    about: About,
    heard: String,
}

impl Quiz {
    pub fn new(about: About) -> Self {
        Self { about, heard: String::new() }
    }
}

#[derive(Clone, Copy)]
pub(super) enum About {
    /// Достигнута ли цель. Ответ, которым модель хочет закончить, лежит в этом сообщении.
    Goal(usize),
    /// Что важно не забыть, когда подробности уберут.
    Notes,
    /// Сколько раз нужно то же самое нажатие.
    Again,
    Same(usize),
}

/// Как задача движется к цели.
#[derive(Default)]
pub(super) struct Way {
    pub quiz: Option<Quiz>,
    pub press: Option<again::Press>,
    /// Выполняется нажатие, а не осмотр.
    pub pressing: bool,
    /// Выписка уже сделана, можно сжимать.
    noted: bool,
    /// Модель уже говорила, что осталось, и с тех пор ничего не сделано.
    owed: bool,
    /// Помощник сдался или дальше нужен пользователь.
    missed: bool,
    haste: usize,
    /// Повороты подряд, после которых ничего не сдвинулось.
    stalls: usize,
    turns: usize,
    /// Удачные шаги после последнего поворота.
    gains: usize,
    /// Действия подряд, которые ничего не дали.
    idle: usize,
    causes: Vec<String>,
    pub known: HashSet<u64>,
    /// После этого сообщения ничего полезного ещё не было.
    mark: usize,
    /// Следующий ответ продолжает прошлый с того же места.
    carry: bool,
    /// Сейчас как раз идёт такое продолжение.
    carried: bool,
    parts: usize,
    /// Сколько секунд над задачей работали до перерыва.
    before: f32,
}

impl Way {
    /// Счёт с начала, но время задачи прежнее.
    pub fn afresh(&self) -> Self {
        Self { before: self.before, ..Self::default() }
    }

    /// Куда вставить строку для человека. Ответ, который ещё пишется или сверяется с целью,
    /// должен остаться последним.
    pub fn make_room(&mut self, end: usize) -> usize {
        match &mut self.quiz {
            Some(Quiz { about: About::Goal(at), .. }) => {
                *at += 1;
                *at - 1
            }
            _ if self.carry => end - 1,
            _ => end,
        }
    }

    pub fn unplaced(&self) -> Option<usize> {
        match self.quiz.as_ref()?.about {
            About::Same(at) => Some(at),
            _ => None,
        }
    }

    /// Другой способ уже искали, и он пока ничего не дал.
    pub fn stuck(&self) -> bool {
        self.stalls > 0
    }
}

impl Turn {
    fn lose_count(&mut self) {
        (self.bad, self.blank, self.halt) = (0, false, None);
        self.repeats.clear();
        self.errors.clear();
        self.watch.restart();
        self.way.idle = 0;
    }
}

impl Agent {
    /// Чем занята модель, пока она отвечает не пользователю, а приложению.
    pub fn musing(&self) -> Option<&'static str> {
        Some(match self.turn.way.quiz.as_ref()?.about {
            About::Goal(_) => "Сверяюсь с целью",
            About::Notes => "Записываю важное",
            About::Again => "Проверяю, нужно ли повторить",
            About::Same(_) => "Читаю сообщение",
        })
    }

    /// Сколько секунд идёт задача вместе с тем, что было до перерыва.
    pub fn worked(&self) -> f32 {
        self.turn.way.before + self.turn.started.map_or(0., |start| start.elapsed().as_secs_f32())
    }

    /// Открывает задачу. `false` — это продолжение прерванной.
    pub(super) fn aim(&mut self, chat: &mut ChatThread) -> bool {
        let fresh = chat.messages.last().is_none_or(|m| m.role == Role::User);
        if let Some(ask) = chat.messages.last_mut().filter(|_| fresh) {
            ask.hint.clear();
            ask.amid = false;
            chat.goal.spent = 0.;
            chat.goal.missed = false;
        }
        chat.goal.open = true;
        self.turn.way.before = chat.goal.spent;
        fresh
    }

    pub(super) fn wonders(&self, chat: &ChatThread, env: &Env) -> bool {
        let Some((last, before)) = chat.messages.split_last() else { return false };
        last.amid && (acts(before) > 0 || plan(before).is_some()) && super::called(env.skills, &last.content).is_none()
    }

    pub(super) fn wonder(&mut self, chat: &mut ChatThread, env: &Env) {
        chat.goal.open = true;
        self.turn.way.quiz = Some(Quiz::new(About::Same(chat.messages.len() - 1)));
        self.generate(chat, env);
    }

    fn placed(&mut self, chat: &mut ChatThread, env: &Env, at: usize, said: &Value) {
        let mut message = chat.messages.remove(at);
        message.amid = false;
        if said["same"] != true {
            chat.push(message);
            return self.set_out(chat, env);
        }
        mend(chat);
        message.added = true;
        chat.push(message);
        (self.turn.way.before, self.turn.way.mark) = (chat.goal.spent, chat.messages.len());
        self.generate(chat, env);
    }

    /// Продолжает с того места, где работу прервали.
    pub(super) fn pick_up(&mut self, chat: &mut ChatThread) {
        let missed = mend(chat);
        let begun = chat.messages.last_mut().filter(|m| unfinished(m));
        if let Some(last) = begun {
            if missed {
                let said = line(&last.content, 400);
                last.aside = Some(Aside::Early);
                hint(chat, &format!(
                    "\n[Ты закончил на этом: «{said}». Пользователь просит продолжать ту же задачу. Если он уже сделал то, что было нужно от него, проверь это и иди дальше. Если нет, возьми способ, которого ещё не пробовал. Сделанное не повторяй.]"
                ));
            } else {
                last.notice = None;
                self.turn.way.carry = true;
            }
        } else if acts(&chat.messages) > 0 {
            hint(
                chat,
                "\n[Работа прерывалась. Продолжай с этого места, сделанное не повторяй. Окна и страницы могли измениться.]",
            );
        }
        self.turn.way.mark = chat.messages.len();
    }

    /// Сколько одинаковых неудач терпеть. После поворота терпения меньше.
    pub(super) fn patience(&self, stuck: &Stuck) -> usize {
        let most = match stuck {
            Stuck::Error(_) => ERRORS,
            Stuck::Repeat(_) => REPEATS,
            _ => SLIPS,
        };
        if self.turn.way.stuck() { TURNS } else { most }
    }

    /// Считает, продвинулось ли дело. `true` — слишком много шагов подряд впустую.
    pub(super) fn weigh(&mut self, chat: &mut ChatThread, key: u64, useful: bool, changed: bool) -> bool {
        let new = useful && self.turn.way.known.insert(key);
        let way = &mut self.turn.way;
        if !new {
            way.idle += 1;
            return way.idle >= if way.stuck() { IDLE / 2 } else { IDLE };
        }
        (way.stalls, way.idle, way.owed, way.mark) = (0, 0, false, chat.messages.len());
        way.gains += 1;
        if changed {
            way.haste = 0;
            // После правки ту же команду запускают снова, и это не повтор.
            self.turn.repeats.clear();
        }
        chat.goal.spent = self.worked();
        false
    }

    /// Бросает неудачный путь и просит модель пойти другим. Если и другие не помогли, заканчивает
    /// честным рассказом.
    pub(super) fn turn_aside(&mut self, chat: &mut ChatThread, env: &Env, stuck: Stuck) {
        if self.heed(chat, env) {
            return;
        }
        self.skip_rest(chat, env, "Не выполнялось.");
        let why = stuck.why();
        let way = &mut self.turn.way;
        if way.gains >= STEADY {
            way.causes.clear();
        }
        let same = way.causes.iter().filter(|cause| **cause == why).count();
        // Запрет — не помеха, которую надо обойти.
        let shut = matches!(stuck, Stuck::Shut);
        let over = shut || way.stalls.max(same) >= TURNS;
        way.causes.push(why.clone());
        (way.stalls, way.turns, way.gains) = (way.stalls + 1, way.turns + 1, 0);
        let start = fold(&mut chat.messages, way.mark);
        self.turn.lose_count();
        (self.turn.doubt, self.turn.last) = (!over, over);
        let tried = failures(&chat.messages[start..], 6);
        let tried = match tried.is_empty() {
            true => String::new(),
            false => format!(" Уже пробовал, не вышло:\n{}\n", tried.join("\n")),
        };
        let goal = context::goal(&chat.messages);
        let plan = plan(&chat.messages).map(|plan| plan.told()).unwrap_or_default();
        let text = if let (Stuck::Enough(_), false) = (&stuck, over) {
            format!(
                "\n[Остановись: {why}. Задача пользователя: {goal}.{plan} Если сделано всё, ответь ему. Если что-то осталось, делай именно это.]"
            )
        } else if over {
            let rest = if shut { "" } else { ", и другие способы не помогли" };
            format!(
                "\n[Инструменты отключены: {why}{rest}.{tried} Задача пользователя: {goal}.{plan} Напиши ему, что сделано, что именно мешает и что нужно от него. Не говори «готово», если это не так.]"
            )
        } else {
            format!(
                "\n[Этот способ не ведёт к цели: {why}.{tried} Задача пользователя: {goal}.{plan} Сделанное раньше остаётся, не повторяй его. Пойми, что именно мешало, и сделай иначе: другой инструмент, другая команда, другой порядок. Если без пользователя никак, скажи ему, что нужно.]"
            )
        };
        let at = anchor(chat, start);
        if let Some(message) = chat.messages.get_mut(at) {
            message.hint = text;
        }
        if !over {
            let mut note = ChatMessage::new(Role::Assistant, "");
            note.notice = Some(stuck.told().into());
            chat.push(note);
        }
        self.generate(chat, env);
    }

    /// Стоит ли перед концом сверяться с целью. После короткого дела это только задержит.
    pub(super) fn doubts(&self, chat: &ChatThread) -> bool {
        if self.turn.last || self.addition.is_some() {
            return false;
        }
        match plan(&chat.messages) {
            Some(plan) if !plan.left.is_empty() => true,
            Some(_) => self.turn.way.turns > 0,
            None => {
                let acts = acts(&chat.messages);
                self.turn.way.turns > 0 || acts >= LONG || acts > 1 && last_call(&chat.messages) == Some("open_app")
            }
        }
    }

    /// Перед концом модель сама решает, всё ли сделано.
    pub(super) fn check_goal(&mut self, chat: &mut ChatThread, env: &Env) {
        let about = About::Goal(chat.messages.len() - 1);
        self.turn.way.quiz = Some(Quiz::new(about));
        self.generate(chat, env);
    }

    /// Спрашивает модель от имени приложения, если пора. `false` — вопросов нет.
    pub(super) fn consult(&mut self, chat: &mut ChatThread, env: &Env, ready: &Ready) -> bool {
        let noted = std::mem::take(&mut self.turn.way.noted);
        let about = self.turn.way.quiz.as_ref().map(|quiz| quiz.about);
        if about.is_none() && (noted || self.turn.last || self.turn.way.carry) {
            return false;
        }
        let system = self.system(chat, env, ready.vision);
        let tools = self.kit(env);
        let limit = self.room(ready, &system, &tools);
        let about = match about {
            Some(about) => about,
            None if crowded(chat, limit) => About::Notes,
            None => return false,
        };
        let (at, ask) = match about {
            About::Goal(at) => {
                let workspace = Places::new(env.workspace(), "").workspace;
                let read = strangers::latest(&chat.messages, &workspace);
                (at, goal_question(&context::asks(&chat.messages, 1_500), &chat.messages[at].content, read))
            }
            About::Notes => (chat.messages.len(), notes_question(&context::goal(&chat.messages))),
            About::Same(at) => {
                let before = context::asks(&chat.messages[..at], 1_500);
                (at, same_question(&before, &chat.messages[at].content))
            }
            About::Again => {
                // Нажатие ещё не сделано, поэтому его в вопросе нет.
                let at = chat.messages.iter().rposition(|m| !m.calls.is_empty());
                let ask = self.turn.way.press.as_ref().map(|press| press.question(chat));
                let Some(both) = at.zip(ask) else {
                    self.turn.way.quiz = None;
                    self.count_again(chat, env, &Value::Null);
                    return true;
                };
                both
            }
        };
        let answer = chat.messages.split_off(at);
        let mut body = match about {
            About::Goal(_) | About::Again | About::Same(_) => self.body(chat, env, ready, system, tools),
            About::Notes => {
                self.compose(chat, limit, env, ready, system, tools)
            }
        };
        chat.messages.extend(answer);
        // Последний результат мог не поместиться. Тогда вопрос задаётся о том, что было до него.
        let room = ((ready.ctx.saturating_sub(1_000)) as f32 * self.ratio) as usize;
        let extra = self.sent.saturating_sub(room);
        let freed = body["messages"].as_array_mut().and_then(|messages| {
            let freed = trim(messages, extra)?;
            let apart = matches!(about, About::Same(_)) && messages.last().is_none_or(|m| m["role"] != "user");
            match apart {
                true => messages.push(json!({"role":"user","content":ask.text.trim_start()})),
                false => append(messages, &ask.text),
            }
            Some(freed)
        });
        let Some(freed) = freed else {
            self.turn.way.quiz = None;
            match about {
                About::Goal(_) => self.finish(chat, None),
                About::Again => self.count_again(chat, env, &Value::Null),
                About::Same(at) => self.placed(chat, env, at, &Value::Null),
                About::Notes => return false,
            }
            return true;
        };
        self.sent = self.sent.saturating_sub(freed) + ask.text.chars().count();
        body["tool_choice"] = json!("none");
        body["temperature"] = json!(0.);
        body["max_tokens"] = json!(ask.longest);
        body["chat_template_kwargs"] = json!({"enable_thinking": false});
        body["response_format"] =
            json!({"type":"json_schema","json_schema":{"name":"answer","strict":true,"schema":ask.schema}});
        self.turn.steps += 1;
        self.turn.way.quiz = Some(Quiz::new(about));
        chat.push(ChatMessage::new(Role::Assistant, ""));
        self.state = State::Thinking { reading: None, tool: None };
        pointer::think(true);
        if let Err(e) = self.host.ask(body) {
            self.finish(chat, Some(format!("{e:#}")));
        }
        true
    }

    /// Слова, которые модель говорит приложению. Остальное возвращается обратно.
    pub(super) fn overheard(&mut self, delta: Delta) -> Option<Delta> {
        let Some(quiz) = &mut self.turn.way.quiz else { return Some(delta) };
        match delta {
            Delta::Text(text) => quiz.heard.push_str(&text),
            Delta::Reading(_) => return Some(delta),
            Delta::Thinking(_) | Delta::Tool(_) => (),
        }
        None
    }

    /// Ответ на вопрос приложения. `false` — модель отвечала не ему.
    pub(super) fn replied(
        &mut self,
        chat: &mut ChatThread,
        env: &Env,
        result: &Result<Reply, Failure>,
    ) -> bool {
        let Some(quiz) = self.turn.way.quiz.take() else { return false };
        #[cfg(test)]
        println!("     ответ приложению: {}", quiz.heard);
        chat.messages.pop();
        match result {
            Ok(reply) => self.learn(reply),
            Err(Failure::Overflow { prompt, .. }) => self.shrink(*prompt),
            Err(_) => (),
        }
        let said = if result.is_ok() { answer(&quiz.heard) } else { Value::Null };
        match quiz.about {
            About::Goal(at) => self.judge(chat, env, at, &said),
            About::Again => self.count_again(chat, env, &said),
            About::Same(at) => self.placed(chat, env, at, &said),
            About::Notes => {
                self.note(chat, &said);
                self.turn.way.noted = true;
                self.generate(chat, env);
            }
        }
        true
    }

    fn judge(&mut self, chat: &mut ChatThread, env: &Env, at: usize, said: &Value) {
        let left = line(said["left"].as_str().unwrap_or_default(), 200);
        let left = left.trim_end_matches('.');
        let way = &mut self.turn.way;
        if said["verdict"] != "more" || left.is_empty() {
            way.missed = said["verdict"] == "user" && !left.is_empty();
            return self.finish(chat, None);
        }
        way.haste += 1;
        let again = std::mem::replace(&mut way.owed, true) || way.haste > HASTE;
        let answer = &mut chat.messages[at];
        if again {
            way.missed = true;
            answer.notice = Some(format!("Осталось: {left}"));
            return self.finish(chat, None);
        }
        if self.heed(chat, env) {
            return;
        }
        let answer = &mut chat.messages[at];
        answer.aside = Some(Aside::Early);
        answer.notice = Some(format!("Ещё не всё: {left}. Продолжаю"));
        (answer.took, answer.speed) = (0., 0.);
        hint(
            chat,
            &format!("\n[Ты хотел закончить, но сделано не всё. Осталось: {left}. Продолжай инструментами, рассказать успеешь в конце.]"),
        );
        self.generate(chat, env);
    }

    fn note(&mut self, chat: &mut ChatThread, said: &Value) {
        let notes = said["notes"].as_array().into_iter().flatten().filter_map(Value::as_str);
        let lines: Vec<_> = notes
            .map(|note| line(note, 200))
            .filter(|note| !note.is_empty())
            .map(|note| format!("- {note}"))
            .collect();
        if lines.is_empty() {
            return;
        }
        let mut message = ChatMessage::new(Role::Assistant, "");
        message.thinking = lines.join("\n");
        message.aside = Some(Aside::Notes);
        chat.push(message);
    }

    /// Ответ не поместился целиком: дописывает его дальше или просит делать меньшими частями.
    pub(super) fn cut_off(&mut self, chat: &mut ChatThread, env: &Env, tool: Option<String>) {
        if self.heed(chat, env) {
            return;
        }
        let empty = chat.messages.last().is_none_or(|m| m.content.trim().is_empty());
        if tool.is_some() || empty {
            self.take_back(chat);
            self.turn.bad += 1;
            if self.turn.bad >= self.patience(&Stuck::Slips) {
                return self.turn_aside(chat, env, Stuck::Slips);
            }
            hint(chat, &match tool {
                Some(name) => format!(
                    "\n[Вызов {name} оборвался: он слишком длинный. Раздели его: сначала создай файл с началом, остальное добавляй следующими вызовами.]"
                ),
                None => "\n[Раздумья заняли всё место. Думай коротко и сразу действуй.]".into(),
            });
            return self.generate(chat, env);
        }
        self.turn.way.parts += 1;
        let Some(last) = chat.messages.last_mut() else { return };
        if self.turn.way.parts > PARTS || looped(&last.content) {
            last.notice = Some("Ответ получился слишком длинным, здесь он остановлен".into());
            last.took = self.worked();
            self.turn.way.missed = true;
            return self.finish(chat, None);
        }
        self.turn.way.carry = true;
        self.generate(chat, env);
    }

    /// Целые вызовы из оборванного ответа выполнены, а про последний модель должна знать, что его не было.
    pub(super) fn mention_torn(&mut self, chat: &mut ChatThread) {
        let Some(name) = self.turn.torn.take() else { return };
        hint(chat, &format!(
            "\n[Вызов {name} не поместился в ответ и не выполнялся. Сделай его сейчас, длинный текст раздели на несколько вызовов.]"
        ));
    }

    /// Следующий ответ дописывается к прошлому сообщению.
    pub(super) fn carries(&mut self, chat: &mut ChatThread) -> bool {
        let carry = std::mem::take(&mut self.turn.way.carry);
        let begun = chat.messages.last_mut().filter(|m| carry && unfinished(m));
        self.turn.way.carried = begun.is_some();
        if let Some(begun) = begun {
            // Пробел или новую строку модель начнёт сама.
            begun.content.truncate(begun.content.trim_end().len());
        }
        self.turn.way.carried
    }

    /// Убирает начатый ответ, чтобы спросить заново. То, что ответ продолжал, остаётся.
    pub(super) fn take_back(&mut self, chat: &mut ChatThread) {
        self.turn.way.carry = std::mem::take(&mut self.turn.way.carried);
        if !self.turn.way.carry {
            chat.messages.pop();
        }
    }

    /// Итог для чата: закончена ли задача и сколько она заняла.
    pub(super) fn close(&mut self, chat: &mut ChatThread, over: bool) {
        if self.turn.way.quiz.take().is_some() && chat.messages.last().is_some_and(ChatMessage::is_blank) {
            chat.messages.pop();
        }
        if self.turn.started.is_some() {
            chat.goal.spent = self.worked();
        }
        chat.goal.open = !over;
        chat.goal.missed = over && (self.turn.last || self.turn.way.missed);
    }
}

pub(super) struct Ask {
    pub text: String,
    pub schema: Value,
    pub longest: usize,
}

/// Последнее прочитанное кладёт рядом само приложение: модель путала его с последним записанным.
fn goal_question(goal: &str, answer: &str, read: Option<&str>) -> Ask {
    let answer = crate::text::clip_middle(answer, 700);
    let left = json!({"type":"string","maxLength":200});
    let verdict = json!({"type":"string","enum":["done","more","user"]});
    // Продолжение модель выписывает раньше, чем решает, что осталось.
    let (seen, next, fields) = match read {
        Some(read) => (
            format!(" Последнее, что ты прочитал: «{}».", crate::text::clip_middle(read, 500)),
            " next: что в этом последнем тексте названо следующим — имя файла, страница или пункт, дословно, или пустая строка, если продолжения там нет.",
            json!({"next":{"type":"string","maxLength":160},"left":left,"verdict":verdict}),
        ),
        None => (String::new(), "", json!({"left":left,"verdict":verdict})),
    };
    let required: Vec<_> = fields.as_object().into_iter().flat_map(|all| all.keys()).collect();
    Ask {
        text: format!(
            "\n\n[Вопрос приложения. Задача пользователя: «{goal}». Ты собираешься закончить и ответить: «{answer}».{seen} Сверь это с просьбой и с тем, что действительно сделано выше. Проверять сделанное ещё раз и предлагать лишнее не нужно. Ответь JSON.{next} left: что из просьбы ещё не сделано, коротко, или пустая строка. verdict: done — сделано всё, more — осталось то, что ты можешь сделать сам, user — дальше нужен пользователь.]"
        ),
        schema: json!({"type":"object","additionalProperties":false,"required":required,"properties":fields}),
        longest: 300,
    }
}

fn same_question(before: &str, said: &str) -> Ask {
    let said = if said.trim().is_empty() { "(только картинка)".into() } else { crate::text::clip_middle(said, 1_500) };
    Ask {
        text: format!(
            "\n\n[Вопрос приложения. Раньше пользователь просил: «{before}». Эта задача не закончена. Сейчас он написал: «{said}». Ответь JSON. wants: чего он хочет этим сообщением, коротко. same: true — он хочет, чтобы ты продолжил ту же задачу, отвечает на твой вопрос о ней, исправляет её или дополняет; false — это другая просьба или просто разговор.]"
        ),
        schema: json!({"type":"object","additionalProperties":false,"required":["wants","same"],
            "properties":{"wants":{"type":"string","maxLength":120},"same":{"type":"boolean"}}}),
        longest: 150,
    }
}

fn notes_question(goal: &str) -> Ask {
    Ask {
        text: format!(
            "\n\n[Вопрос приложения. Подробности выше сейчас уберут из твоей памяти, останется список сделанного. Задача пользователя: {goal}. Выпиши то, без чего её не закончить: найденные числа, имена, пути, принятые решения, что не сработало и почему, на чём остановился. Ответь JSON. notes: до шести коротких строк.]"
        ),
        schema: json!({"type":"object","additionalProperties":false,"required":["notes"],
            "properties":{"notes":{"type":"array","maxItems":6,
                "items":{"type":"string","maxLength":200}}}}),
        longest: 600,
    }
}

/// Модель может обернуть JSON в разметку.
fn answer(text: &str) -> Value {
    let inside = text.find('{').zip(text.rfind('}')).filter(|(from, to)| from < to);
    inside.and_then(|(from, to)| serde_json::from_str(&text[from..=to]).ok()).unwrap_or_default()
}

fn last_call(messages: &[ChatMessage]) -> Option<&str> {
    messages.iter().rev().flat_map(|m| m.calls.iter().rev()).next().map(|call| call.name.as_str())
}

/// Подробности длинной задачи больше не помещаются, сейчас часть из них пропадёт.
fn crowded(chat: &ChatThread, limit: usize) -> bool {
    let from = chat.window.steps.max(context::task(&chat.messages));
    let seen = chat.messages.iter().skip(from).filter(|m| m.aside.is_none() && m.tool.is_some());
    seen.count() >= LONG && chat.window.size(chat, limit) > limit
}

/// Убирает последние шаги целиком, пока не освободит столько места. Возвращает, сколько вышло.
fn trim(messages: &mut Vec<Value>, extra: usize) -> Option<usize> {
    let mut freed = 0;
    while freed < extra {
        while let Some(last) = messages.pop() {
            freed += context::measure(&last);
            if last["role"] == "assistant" {
                break;
            }
        }
        if messages.len() < 2 {
            return None;
        }
    }
    Some(freed)
}

fn append(messages: &mut [Value], text: &str) {
    let Some(last) = messages.last_mut() else { return };
    match &mut last["content"] {
        Value::String(content) => content.push_str(text),
        Value::Array(parts) => parts.push(json!({"type":"text","text":text})),
        _ => (),
    }
}

fn mend(chat: &mut ChatThread) -> bool {
    let missed = std::mem::take(&mut chat.goal.missed);
    let unsaid = |m: &ChatMessage| {
        m.role == Role::Assistant && m.is_blank() && m.notice.is_none() && m.aside.is_none()
    };
    while chat.messages.last().is_some_and(unsaid) {
        chat.messages.pop();
    }
    set_apart(&mut chat.messages);
    if let Some(asked) = chat.messages.iter().rposition(|m| !m.calls.is_empty()) {
        let answered = |id: &str| {
            let mut results = chat.messages[asked..].iter().filter_map(|m| m.tool.as_ref());
            results.any(|t| t.call_id == id)
        };
        let calls = chat.messages[asked].calls.clone();
        for call in calls.into_iter().filter(|call| !answered(&call.id)).collect::<Vec<_>>() {
            let text = "Неизвестно, выполнилось ли это: работа прервалась. Проверь, прежде чем повторять.";
            let mut message = ChatMessage::new(Role::Tool, text);
            message.tool = Some(ToolResult {
                call_id: call.id,
                title: super::kinds::of(&call.name).label.into(),
                outcome: Outcome::Failed,
                observation: false,
            });
            chat.push(message);
        }
    }
    let at = anchor(chat, chat.messages.len());
    if let Some(message) = chat.messages.get_mut(at).filter(|_| missed) {
        message.hint.clear();
    }
    missed
}

fn unfinished(message: &ChatMessage) -> bool {
    message.role == Role::Assistant
        && message.calls.is_empty()
        && message.aside.is_none()
        && !message.content.trim().is_empty()
}

/// Напоминания, которые пришли в перерыве, не должны стать началом ответа.
fn set_apart(messages: &mut [ChatMessage]) {
    let notes = messages.iter().rev().take_while(|m| m.planned == Some(Planned::Note)).count();
    let from = messages.len() - notes;
    messages[from..].iter_mut().for_each(|note| note.aside = Some(Aside::Apart));
    if from.checked_sub(1).is_some_and(|last| unfinished(&messages[last])) {
        messages[from - 1..].rotate_left(1);
    }
}

/// Последнее из прочитанного моделью до этого места.
fn anchor(chat: &ChatThread, before: usize) -> usize {
    let Window { steps, .. } = chat.window;
    let task = context::task(&chat.messages);
    let read = |i: &usize| {
        let m = &chat.messages[*i];
        m.aside.is_none() && (m.role == Role::User || m.role == Role::Tool && *i >= steps)
    };
    (task..before).rev().find(read).unwrap_or(task)
}

/// Приписка к последнему, что прочитала модель. Отдельное сообщение заставило бы её перечитать всю
/// задачу: по шаблону Qwen после него иначе выглядит всё, что было раньше.
pub(super) fn hint(chat: &mut ChatThread, text: &str) {
    let at = anchor(chat, chat.messages.len());
    if let Some(message) = chat.messages.get_mut(at).filter(|m| !m.hint.contains(text)) {
        message.hint.push_str(text);
    }
}

/// Прячет от модели шаги неудачного пути. Возвращает, где он начался.
fn fold(messages: &mut [ChatMessage], mark: usize) -> usize {
    let ask = messages.iter().rposition(|m| m.role == Role::User).map_or(0, |i| i + 1);
    let from = mark.max(ask).min(messages.len());
    let start = messages[from..].iter().position(|m| !m.calls.is_empty());
    let start = start.map_or(messages.len(), |i| from + i);
    for message in &mut messages[start..] {
        let blank = message.role == Role::Assistant && message.is_blank();
        if message.aside.is_none() && !blank {
            message.aside = Some(Aside::Failed);
        }
    }
    start
}

/// Текст пошёл по кругу: в его конце почти нет новых слов.
fn looped(text: &str) -> bool {
    let end = crate::text::tail(text, 2_000);
    let before = &text[..text.len() - end.len()];
    let known: HashSet<&str> = before.split_whitespace().collect();
    // Первое слово могло оказаться разрезанным.
    let words: Vec<_> = end.split_whitespace().skip(1).collect();
    let new = words.iter().filter(|word| !known.contains(*word)).count();
    !before.is_empty() && new * 30 < words.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_found_inside_any_wrapping() {
        assert_eq!(answer("```json\n{\"left\":\"\"}\n```")["left"], "");
        assert_eq!(answer("не знаю"), Value::Null);
        assert_eq!(answer("} {"), Value::Null);
    }

    #[test]
    fn a_loop_in_a_text_is_noticed() {
        let honest: String = (0..1_500).map(|i| format!("слово{i} ")).collect();
        assert!(!looped(&honest) && !looped("коротко"));
        assert!(looped(&"одно и то же снова ".repeat(400)));
    }

    #[test]
    fn a_reminder_does_not_become_an_answer() {
        let mut note = ChatMessage::new(Role::Assistant, "Напоминание: чай");
        note.planned = Some(Planned::Note);
        let mut messages = [ChatMessage::new(Role::User, "а"), ChatMessage::new(Role::Assistant, "Нача"), note];
        set_apart(&mut messages);
        assert_eq!((messages[1].aside, messages[2].content.as_str()), (Some(Aside::Apart), "Нача"));
        assert!(messages[2].aside.is_none());
        set_apart(&mut messages[..2]);
        set_apart(&mut []);
        assert_eq!(messages[1].content, "Напоминание: чай");
    }

    #[test]
    fn only_whole_steps_are_dropped() {
        let step = |id: &str| {
            [json!({"role":"assistant","content":"","tool_calls":[{"id":id}]}), json!({"role":"tool","content":"текст"})]
        };
        let mut messages = vec![json!({"role":"system","content":"с"}), json!({"role":"user","content":"п"})];
        messages.extend(step("1").into_iter().chain(step("2")));
        assert_eq!((trim(&mut messages, 0), messages.len()), (Some(0), 6));
        assert!(trim(&mut messages, 1) > Some(1) && messages.len() == 4);
        assert_eq!(messages[3]["role"], "tool");
        assert!(trim(&mut messages, 1).is_some() && messages.len() == 2);
        assert_eq!(trim(&mut messages, 1), None);
    }
}
