use super::{
    Agent, Decision, Env, Output, Question, State, context, foreign,
    goal::Stuck,
    guard::{Shut, instead},
    kinds::{self, Nature},
    lesson,
    policy::{self, Places, Risk},
    recall,
    recap::line,
    strangers,
    taught,
    tools::{self, Tool},
    undo,
    watch::{self, Advice},
};
use crate::{
    agenda::Step,
    browser,
    computer::{self, Approval, Consent, DesktopAction, Observation},
    pointer,
    storage::{ChatMessage, ChatThread, Mode, Outcome, Role, ToolCall, ToolResult},
};
use anyhow::{Error, Result, ensure};
use serde_json::Value;
use std::{
    sync::{Arc, atomic::AtomicBool},
    thread,
};

/// Столько вызовов в одном ходе. Ход побольше не ужать, когда место в памяти модели кончается.
pub(super) const PORTION: usize = 16;
/// Столько пропущенных вызовов называется по одному.
const SHOWN: usize = 12;
const FAILED: &str = "Не выполнялось: предыдущий шаг не удался.";
pub(super) const PRIVATE: &str = "Это служебная папка приложения: переписка, настройки, журнал. Ответа на задачу там нет, а всё важное из разговора у тебя уже есть";
pub(super) const LOGINS: &str = "Профиль браузера закрыт: в нём пароли и входы пользователя. Не читай его, не копируй и не запускай браузер заново";
const ROBOT: &str = "Проверку «я не робот» проходит только пользователь. Попроси его сделать это в окне браузера и остановись";

/// Действия: спросить разрешение, выполнить и рассказать модели, что вышло.
impl Agent {
    pub(super) fn next(&mut self, chat: &mut ChatThread, env: &Env) {
        if self.heed(chat, env) {
            return;
        }
        let places = Places::new(env.workspace(), env.settings.picture_folder());
        let vision = self.host.ready().is_some_and(|r| r.vision);
        let mode = env.settings.mode;
        while let Some(call) = self.upcoming(chat) {
            let parsed = foreign::parse(&call, &self.offer, &self.servers)
                .map(|deed| deed.map(Tool::Foreign))
                .unwrap_or_else(|| tools::parse(&call, &places.workspace, vision))
                .and_then(|tool| permitted(&tool, env, chat).map(|()| tool))
                .and_then(|tool| prepared(tool, env, chat));
            let tool = match parsed {
                Ok(tool) => tool,
                Err(e) => {
                    if self.rejected(chat, env, kinds::of(&call.name).label, &e) {
                        return;
                    }
                    continue;
                }
            };
            if matches!(tool, Tool::Command { .. }) {
                return self.examine(env, tool);
            }
            let acts = match &tool {
                Tool::Desktop(action) => !action.read_only(),
                Tool::Browse(request) => request.action.touches(),
                _ => false,
            };
            if let Some(why) = self.turn.halt.filter(|_| acts) {
                self.turn.skipped = true;
                self.record(chat, env, &tool.title(), Output::text(why.into()), true);
                continue;
            }
            if self.asks_again(chat, env, &call, &tool) {
                return;
            }
            let risk = match &tool {
                Tool::Page { url, .. } if given(&chat.messages, url) => Risk::Free,
                Tool::Site { url }
                | Tool::Browse(browser::Request { action: browser::Action::Open { url }, .. })
                    if !browser::local(url) && given(&chat.messages, url) =>
                {
                    Risk::Free
                }
                tool => tool.risk(&places),
            };
            let risk = match recall::guard(&tool, &chat.messages) {
                Some(why) if !matches!(risk, Risk::Danger(_)) => Risk::Danger(why),
                _ => risk,
            };
            let unasked = strangers::unasked(&tool, &chat.messages, &places.workspace);
            let ask = match risk {
                Risk::Danger(why) => Some(Some(why)),
                Risk::Ask if (mode != Mode::Auto || unasked) && !self.turn.granted => Some(None),
                _ => None,
            };
            return match (ask, tool) {
                (Some(None), Tool::Desktop(action)) => {
                    self.control(chat, env, action, Approval::Check)
                }
                (Some(danger), tool) => {
                    self.inquire(tool, danger, "", if unasked { strangers::UNASKED } else { "" });
                }
                (None, Tool::Desktop(action)) if action.restricted() => {
                    self.control(chat, env, action, Approval::Trusted)
                }
                (None, tool) => self.run(chat, env, tool),
            };
        }
        if self.turn.alone {
            return self.conclude(chat);
        }
        self.mention_torn(chat);
        self.generate(chat, env);
    }

    /// Следующий вызов. Остаток длинного ответа идёт новым ходом, модель для этого не спрашивают.
    fn upcoming(&mut self, chat: &mut ChatThread) -> Option<ToolCall> {
        if self.turn.queue.is_empty() && !self.turn.later.is_empty() {
            chat.push(ChatMessage::new(Role::Assistant, ""));
            self.deal(chat);
        }
        self.turn.queue.front().cloned()
    }

    /// Записывает в последнее сообщение вызовы, которые пойдут этим ходом.
    pub(super) fn deal(&mut self, chat: &mut ChatThread) {
        let Some(last) = chat.messages.last_mut() else { return };
        let count = self.turn.later.len().min(PORTION);
        last.calls = self.turn.later.drain(..count).collect();
        self.turn.queue = last.calls.clone().into();
    }

    /// Вызов отклонён без вопроса. Истина — таких слишком много, и дальше задача уже идёт иначе.
    pub(super) fn rejected(&mut self, chat: &mut ChatThread, env: &Env, title: &str, error: &Error) -> bool {
        self.turn.halt = Some(FAILED);
        self.turn.bad += 1;
        let output = Output { failed: true, ..Output::text(format!("{error:#}")) };
        self.record(chat, env, title, output, false);
        let stuck = if error.is::<Shut>() && self.turn.guard.pushed() {
            Stuck::Shut
        } else if self.turn.bad >= self.patience(&Stuck::Slips) {
            Stuck::Slips
        } else {
            return false;
        };
        self.turn_aside(chat, env, stuck);
        true
    }

    pub(super) fn ask(&mut self, tool: Tool, danger: Option<&'static str>, window: bool) {
        pointer::think(false);
        self.questions += 1;
        self.state = State::Asking(Question {
            id: self.questions,
            title: tool.title(),
            detail: tool.detail(),
            danger,
            window,
            told: false,
            replaces: matches!(&tool, Tool::Write { path, .. } if path.exists()),
            tool,
        });
    }

    pub fn decide(&mut self, chat: &mut ChatThread, env: &Env, decision: Decision) {
        let State::Asking(question) = std::mem::take(&mut self.state) else { return };
        match (decision, question.tool) {
            (Decision::Deny, tool) => {
                let output = self.declined();
                self.record(chat, env, &tool.title(), output, true);
                self.skip_rest(chat, env, "Не выполнялось.");
                self.finish(chat, None);
            }
            (Decision::More, Tool::Desktop(action)) if question.window => {
                self.control(chat, env, action, Approval::GrantWindow)
            }
            (Decision::More, Tool::Browse(request)) if question.window => {
                self.turn.sites.extend(request.aim.as_ref().map(|aim| aim.site.clone()));
                self.browse(chat, env, request);
            }
            (decision, tool @ Tool::Command { .. }) => {
                self.allowed(tool, decision, question.danger.is_some())
            }
            (decision, tool) => {
                if decision == Decision::More && question.danger.is_none() {
                    self.turn.granted = true;
                }
                self.run(chat, env, tool)
            }
        }
    }

    pub(super) fn run(&mut self, chat: &mut ChatThread, env: &Env, tool: Tool) {
        if let Tool::Desktop(action) = tool {
            let approval = if action.restricted() { Approval::Once } else { Approval::Ordinary };
            return self.control(chat, env, action, approval);
        }
        if let Tool::Browse(request) = tool {
            return self.browse(chat, env, request);
        }
        self.turn.smooth = false;
        if let Tool::Helpers { tasks } = &tool {
            return self.gather(chat, env, tasks);
        }
        if let Tool::Skill { name } = &tool {
            self.state = State::Working(tool.title());
            return self.completed(chat, env, taught(env.skills, name));
        }
        if let Tool::Schedule(step) = &tool {
            self.state = State::Working(tool.title());
            let free = env.settings.mode == Mode::Auto || self.turn.granted;
            let output = match self.agenda.work(step, &chat.id, free, chrono::Local::now()) {
                Ok(text) => Output { settled: *step != Step::List, ..Output::text(text) },
                Err(e) => Output { failed: true, ..Output::text(format!("{e:#}")) },
            };
            return self.completed(chat, env, output);
        }
        if let Tool::Learn(lesson) = &tool {
            self.state = State::Working(tool.title());
            let kept = lesson.keep(&env.store.skills());
            self.learned |= kept.is_ok();
            let output = kept.map(Output::done);
            let output = output.unwrap_or_else(|e| Output { failed: true, ..Output::text(format!("{e:#}")) });
            return self.completed(chat, env, output);
        }
        if let Tool::Plan(plan) = &tool {
            self.state = State::Working(tool.title());
            let said = if plan.left.is_empty() { "План выполнен." } else { "Записано." };
            return self.completed(chat, env, Output::text(said.into()));
        }
        if let Tool::Hand { path } = &tool {
            self.state = State::Working(tool.title());
            let offered = self.parcels.offer(path);
            let output = offered.unwrap_or_else(|e| Output { failed: true, ..Output::text(format!("{e:#}")) });
            return self.completed(chat, env, output);
        }
        if matches!(tool, Tool::Open { .. } | Tool::Show { .. }) {
            self.turn.window = None;
            self.turn.halt = Some("Не выполнялось. Программа открывается, вызови look.");
        }
        if matches!(tool, Tool::Site { .. }) {
            self.turn.window = None;
        }
        self.state = State::Working(tool.title());
        if let Tool::Undo { task, .. } = tool {
            return self.work(undo::job(chat, env, task));
        }
        if let Tool::Recall { query, number } = tool {
            return self.recall(chat, env, query, number);
        }
        let vision = self.host.ready().is_some_and(|r| r.vision);
        if let Tool::Foreign(deed) = tool {
            let servers = self.servers.clone();
            return self.work(move |cancel| deed.run(&servers, vision, cancel));
        }
        self.launch(env, tool, vision);
    }

    pub(super) fn launch(&mut self, env: &Env, tool: Tool, vision: bool) {
        let (memory, trail) = (env.store.memory_path(), self.turn.trail.clone());
        self.work(move |cancel| tool.run(&memory, vision, &trail, cancel));
    }

    pub(super) fn work(&mut self, job: impl FnOnce(&AtomicBool) -> Result<Output> + Send + 'static) {
        self.job += 1;
        self.cancel = Arc::default();
        let (tx, number, cancel, wake) =
            (self.tx.clone(), self.job, self.cancel.clone(), self.wake.clone());
        thread::spawn(move || {
            let work = std::panic::AssertUnwindSafe(|| job(&cancel));
            let result = std::panic::catch_unwind(work)
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Внутренняя ошибка инструмента")));
            let _ = tx.send((number, result));
            wake();
        });
    }

    fn control(
        &mut self,
        chat: &mut ChatThread,
        env: &Env,
        mut action: DesktopAction,
        approval: Approval,
    ) {
        if let Err(e) = action.aim(self.turn.window) {
            self.state = State::Working(Tool::Desktop(action).title());
            let output = Output { failed: true, ..Output::text(format!("{e:#}")) };
            return self.completed(chat, env, output);
        }
        action.bind_observation(self.turn.snapshot.as_deref());
        if self.turn.target.starts_with("soffice.bin") {
            action.prefer_foreground_for_calc();
        }
        self.state = State::Working(Tool::Desktop(action.clone()).title());
        self.pending_action = Some(action.clone());
        let request = computer::Request { action, approval, task: self.turn.id.clone(), harm: policy::harm };
        if let Err(e) = self.computer.submit(request, self.wake.clone()) {
            let output = Output { failed: true, ..Output::text(format!("{e:#}")) };
            self.completed(chat, env, output);
        }
    }

    pub(super) fn desktop(&mut self, chat: &mut ChatThread, env: &Env, event: computer::Event) {
        if !matches!(self.state, State::Working(_)) {
            return;
        }
        let Some(action) = self.pending_action.take() else { return };
        match event {
            computer::Event::NeedsConsent(Consent::Harm(label, why)) => {
                self.ask(Tool::Desktop(action), Some(why), false);
                if let State::Asking(question) = &mut self.state {
                    question.title = format!("Нажимаю «{}»", crate::text::clip(&label, 60));
                }
            }
            computer::Event::NeedsConsent(consent) => {
                self.ask(Tool::Desktop(action), None, consent == Consent::OfferWindow)
            }
            computer::Event::Failed(e) => {
                self.turn.snapshot = None;
                let output = Output { failed: true, ..Output::text(e) };
                self.completed(chat, env, output);
            }
            computer::Event::Done(seen) => {
                let output = self.observed(env, &action, seen);
                self.completed(chat, env, output);
            }
        }
    }

    fn browse(&mut self, chat: &mut ChatThread, env: &Env, request: browser::Request) {
        self.state = State::Working(Tool::Browse(request.clone()).title());
        self.visit = Some(request.clone());
        if let Err(e) = self.browser.submit(request, self.wake.clone()) {
            let output = Output { failed: true, ..Output::text(format!("{e:#}")) };
            self.completed(chat, env, output);
        }
    }

    pub(super) fn visited(&mut self, chat: &mut ChatThread, env: &Env, event: browser::Event) {
        if !matches!(self.state, State::Working(_)) {
            return;
        }
        let Some(request) = self.visit.take() else { return };
        let output = match event {
            browser::Event::Aimed(aim) if aim.robot => {
                Output { failed: true, ..Output::text(ROBOT.into()) }
            }
            browser::Event::Aimed(aim) => {
                let trusted = env.settings.mode == Mode::Auto
                    || self.turn.granted
                    || self.turn.sites.contains(&aim.site);
                let risk = policy::touch(&request.action, &aim);
                let request = browser::Request { aim: Some(aim), ..request };
                return match risk {
                    Risk::Danger(why) => self.ask(Tool::Browse(request), Some(why), false),
                    Risk::Ask if !trusted => self.ask(Tool::Browse(request), None, true),
                    _ => self.browse(chat, env, request),
                };
            }
            browser::Event::Failed(e) => {
                let observation = e.contains("<page>");
                Output { failed: true, observation, ..Output::text(e) }
            }
            browser::Event::Done(seen) => {
                self.turn.smooth = seen.changed;
                if seen.moved {
                    self.turn.halt = Some("Не выполнялось. Сначала посмотри, что стало со страницей.");
                }
                Output { observation: seen.full, ..Output::text(seen.text) }
            }
        };
        self.completed(chat, env, output);
    }

    fn observed(&mut self, env: &Env, action: &DesktopAction, seen: Observation) -> Output {
        let mut text = seen.text;
        if seen.files {
            let example = Places::new(env.workspace(), "").workspace.join("имя.txt");
            text.push_str(&format!(
                "\nЗдесь выбирают файл. Введи сразу полный путь через type_text с enter=true, например {}",
                example.display()
            ));
        }
        if seen.moved || action.leads_elsewhere() {
            self.turn.halt = Some("Не выполнялось. Сначала посмотри, что стало с окном.");
        } else if !seen.verified && matches!(action, DesktopAction::TypeText { .. }) {
            self.turn.halt = Some("Не выполнялось. Сначала проверь, появился ли текст.");
        }
        self.turn.smooth = seen.verified;
        let whole_screen = matches!(action, DesktopAction::Screenshot { window_id: None });
        let image = seen.image.and_then(|bytes| {
            // По точкам снимка окна модель кликает, его размер менять нельзя.
            if whole_screen { crate::images::shrink(&bytes).ok() } else { Some(bytes) }
        });
        if seen.window.is_some() || !action.read_only() {
            self.turn.snapshot = seen.snapshot_id;
            self.turn.window = seen.window;
            self.turn.target = seen.target;
        }
        let observation = seen.full || image.is_some();
        Output { text, image, observation, ..Output::default() }
    }

    pub(super) fn completed(&mut self, chat: &mut ChatThread, env: &Env, mut output: Output) {
        let title = match &self.state {
            State::Working(title) => title.clone(),
            _ => String::new(),
        };
        let said = output.text.clone();
        let mut stuck = None;
        if output.failed {
            self.turn.halt = Some(FAILED);
            self.turn.smooth = false;
            let count = self.turn.errors.entry(said.clone()).or_default();
            *count += 1;
            let (count, error) = (*count, Stuck::Error(said.clone()));
            if count >= self.patience(&error) {
                stuck = Some(error);
            } else if count >= 3 {
                output.text.push_str(
                    "\n[Эта ошибка повторяется. Такой способ сейчас не работает: сделай иначе или объясни пользователю, что мешает]",
                );
            }
        } else {
            self.turn.bad = 0;
            self.turn.errors.clear();
            self.turn.smooth |= output.settled && !self.turn.skipped;
        }
        self.reassure(&mut output);
        let Some(call) = self.turn.queue.front().cloned() else { return self.next(chat, env) };
        let key = watch::mark(&call, &said);
        let count = self.turn.repeats.entry(key).or_default();
        *count += 1;
        let (count, repeat) = (*count, Stuck::Repeat(title.clone()));
        if count >= self.patience(&repeat) {
            stuck = stuck.or(Some(repeat));
        } else if count >= 3 {
            output.text.push_str(
                "\n[Этот вызов уже давал тот же результат. Попробуй другой способ или спроси пользователя]",
            );
        }
        let acted = !output.failed && call.name != kinds::PLAN;
        let fruitful = acted || output.changed;
        let nature = kinds::of(&call.name).nature;
        let changed = match nature {
            Nature::Looks | Nature::Checks => output.changed,
            Nature::Inputs => self.turn.smooth,
            Nature::Changes => !foreign::reads(&call, &self.offer, &self.servers),
        };
        if acted && (changed || call.name == "run_command") {
            self.turn.guard.moved_on();
        }
        if fruitful && stuck.is_none() && self.advise(chat, &call, &said, changed, &mut output) {
            stuck = Some(Stuck::Circle);
        }
        let useful = fruitful && !self.turn.watch.old();
        self.record(chat, env, &title, output, false);
        // Если страница сменилась, та же кнопка на ней уже другая.
        let moved = acted && self.turn.halt.is_some();
        let looked = !moved && nature != Nature::Changes;
        let needed = self.pressed(&call, &title, &said, acted && changed && !moved, looked);
        let step = match nature {
            Nature::Inputs | Nature::Checks => watch::worded(&call, &said),
            _ => key,
        };
        if needed {
            self.turn.way.known.remove(&step);
        }
        if self.weigh(chat, step, useful, changed) {
            stuck = stuck.or(Some(Stuck::Circle));
        }
        match stuck {
            Some(stuck) => self.turn_aside(chat, env, stuck),
            None => self.next(chat, env),
        }
    }

    /// Осмотр сразу после подтверждённого действия — лишняя проверка, долго думать над ней незачем.
    fn reassure(&mut self, output: &mut Output) {
        let checks = self.turn.queue.front().is_some_and(|call| {
            let page = call.name == kinds::BROWSER && call.arguments.contains("\"look\"");
            page || kinds::of(&call.name).nature == Nature::Checks
        });
        if checks && self.turn.proven && !output.failed {
            self.turn.smooth = true;
            output.text.push_str(
                "\n[Прошлое действие уже подтверждено. Если задача выполнена, сразу ответь. Если нет, делай следующий шаг.]",
            );
        }
        self.turn.proven = self.turn.smooth && !checks;
    }

    /// Сравнивает долгие поиски с задачей. `true` — этот путь исчерпан.
    fn advise(
        &mut self,
        chat: &ChatThread,
        call: &ToolCall,
        said: &str,
        changed: bool,
        output: &mut Output,
    ) -> bool {
        let goal = context::goal(&chat.messages);
        output.text.push_str(&match self.turn.watch.step(call, said, changed) {
            Advice::Go => return false,
            Advice::Stop => return true,
            Advice::Warn if self.turn.way.stuck() => return true,
            Advice::Check => format!(
                "\n[Сверься с задачей пользователя: {goal}. Если просмотрено ещё не всё нужное, продолжай с того же места. Если всё, переходи к следующей части. Если этот способ к цели не ведёт, выбери другой.]"
            ),
            Advice::Warn => format!(
                "\n[Нового в результатах нет уже несколько шагов. Не повторяй этот способ с другими словами. Задача пользователя: {goal}. Реши, чего именно не хватает, и сделай иначе или скажи, что мешает.]"
            ),
        });
        self.turn.doubt = true;
        false
    }

    pub(super) fn record(&mut self, chat: &mut ChatThread, env: &Env, title: &str, out: Output, denied: bool) {
        let Some(call) = self.turn.queue.pop_front() else { return };
        let mut message = ChatMessage::new(Role::Tool, out.text);
        message.looked = out.looked;
        let vision = self.host.ready().is_some_and(|r| r.vision);
        // Снимок окна нужен модели, а картинку от сервера просил показать пользователь.
        if let Some(bytes) = out.image.filter(|_| vision || foreign::named(&call.name))
            && let Ok(name) = env.store.save_image(&bytes)
        {
            message.images.push(name);
        }
        message.tool = Some(ToolResult {
            call_id: call.id,
            title: title.to_owned(),
            outcome: match (denied, out.failed) {
                (true, _) => Outcome::Denied,
                (_, true) => Outcome::Failed,
                _ => Outcome::Ok,
            },
            observation: out.observation,
        });
        chat.push(message);
    }

    /// До каких вызовов ещё не дошло. Одни отказы маленькая модель принимает за сделанное.
    /// Стоит перед дополнением пользователя: после него этот список перебивал бы его слова.
    pub(super) fn unmade(&self) -> String {
        let calls = self.turn.queue.iter().chain(&self.turn.later).map(aimed);
        let calls: Vec<_> = calls.chain(self.turn.torn.clone()).collect();
        if calls.is_empty() {
            return String::new();
        }
        let more = calls.len().saturating_sub(SHOWN);
        let mut list: String = calls.iter().take(SHOWN).map(|call| format!("\n- {call}")).collect();
        if more > 0 {
            list.push_str(&format!("\n- и ещё {more}"));
        }
        format!("\n\n[Эти вызовы не выполнены, и ничего из них не сделано:{list}]")
    }

    pub(super) fn skip_rest(&mut self, chat: &mut ChatThread, env: &Env, why: &str) {
        self.turn.later.clear();
        self.turn.torn = None;
        while let Some(call) = self.turn.queue.front().cloned() {
            self.record(chat, env, kinds::of(&call.name).label, Output::text(why.into()), true);
        }
    }
}

/// Инструмент и то, к чему он относится: «write_file C:\Отчёт.txt».
fn aimed(call: &ToolCall) -> String {
    const MAIN: [&str; 9] = ["path", "from", "command", "url", "query", "name", "what", "text", "key"];
    let given: Value = serde_json::from_str(&call.arguments).unwrap_or_default();
    let any = || given.as_object().and_then(|all| all.values().find_map(Value::as_str));
    let main = MAIN.iter().find_map(|key| given[*key].as_str()).or_else(any);
    line(&format!("{} {}", call.name, main.unwrap_or_default()), 200)
}

pub(super) fn given(messages: &[ChatMessage], url: &str) -> bool {
    let retold = |m: &ChatMessage| {
        let id = m.tool.as_ref().map(|t| &t.call_id);
        let mut calls = messages.iter().flat_map(|m| &m.calls);
        id.is_some() && calls.any(|c| c.name == kinds::HELPERS && Some(&c.id) == id)
    };
    let sources = messages.iter().filter(|m| matches!(m.role, Role::User | Role::Tool));
    sources.rev().any(|m| crate::web::mentioned(url, &m.content) && !retold(m))
}

/// Узнаёт о том, что модель не назвала сама, чтобы в вопросе было видно, что произойдёт.
fn prepared(tool: Tool, env: &Env, chat: &ChatThread) -> Result<Tool> {
    match tool {
        Tool::Undo { .. } => undo::latest(chat, env),
        Tool::Learn(draft) => lesson::compose(*draft, chat, env),
        tool => Ok(tool),
    }
}

/// Что выключено в настройках и куда модели нельзя, решается здесь, а не в самих инструментах.
fn permitted(tool: &Tool, env: &Env, chat: &ChatThread) -> Result<()> {
    let settings = env.settings;
    let looks = matches!(tool, Tool::Search { .. } | Tool::Page { .. });
    let online = looks || matches!(tool, Tool::Play { .. });
    ensure!(settings.web || !online, "Поиск в интернете выключен пользователем");
    let recalls = matches!(tool, Tool::Recall { .. });
    ensure!(settings.recall || !recalls, "Поиск по прошлым чатам выключен в настройках");
    let talk = looks
        || recalls
        || matches!(tool, Tool::Remember { .. } | Tool::Helpers { .. } | Tool::Skill { .. });
    ensure!(settings.mode != Mode::Chat || talk, "Доступ к компьютеру выключен пользователем");
    let window = matches!(tool, Tool::Desktop(_) | Tool::Open { .. } | Tool::Show { .. } | Tool::Window { .. });
    ensure!(settings.windows || !window, "Управление окнами выключено в настройках");
    let page = matches!(tool, Tool::Browse(_));
    ensure!(settings.browser || !page, "Браузер выключен в настройках");
    let phone = matches!(tool, Tool::Hand { .. });
    ensure!(settings.phone || !phone, "Доступ с телефона выключен в настройках");
    let helpers = matches!(tool, Tool::Helpers { .. });
    ensure!(settings.helpers > 0 || !helpers, "Помощники выключены в настройках");
    ensure!(!tool.pries() || policy::invited(&chat.messages), Shut(PRIVATE.into()));
    ensure!(!tool.logins(), Shut(format!("{LOGINS}. {}", instead(settings))));
    Ok(())
}
