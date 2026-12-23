//! «Верни как было»: какую задачу вернуть и как об этом рассказать.
use super::{
    Agent, Env, Output, Turn, foreign,
    kinds::{self, BROWSER, Nature, UNDO},
    tools::Tool,
};
use crate::{
    journal::{Fate, Outlook, Report, Trail},
    storage::{ChatMessage, ChatThread, Outcome, Role, ToolCall},
    text::clip,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::Instant,
};

const NOTHING: &str = "Возвращать нечего. В этом чате помощник не менял файлы сам, или всё уже возвращено, \
     или прежние файлы были слишком большими для запасной копии. Команды и действия в окнах, на сайтах и через серверы отменить нельзя";

/// С этого сообщения начинается новая задача. Дополнение её только продолжает.
pub fn begins(message: &ChatMessage) -> bool {
    message.role == Role::User && !message.added
}

/// Номер задачи. Повтор той же просьбы попадает в ту же задачу.
pub fn number(ask: &ChatMessage) -> i64 {
    ask.created_at.timestamp_micros()
}

fn line(text: &str) -> String {
    clip(&text.split_whitespace().collect::<Vec<_>>().join(" "), 80)
}

pub(super) fn trail(chat: &ChatThread, env: &Env) -> Trail {
    let ask = chat.messages.iter().rev().find(|message| begins(message));
    ask.map_or_else(Trail::default, |ask| {
        let about = if ask.content.trim().is_empty() { "Картинка" } else { &ask.content };
        env.store.journal.trail(&chat.id, number(ask), &line(about))
    })
}

/// Сообщения одной задачи.
pub fn span(messages: &[ChatMessage], task: i64) -> &[ChatMessage] {
    let Some(start) = messages.iter().position(|m| begins(m) && number(m) == task) else {
        return &[];
    };
    let own = &messages[start..];
    let next = own.iter().skip(1).position(begins);
    &own[..next.map_or(own.len(), |next| next + 1)]
}

fn acts(call: &ToolCall) -> bool {
    let arguments: Value = serde_json::from_str(&call.arguments).unwrap_or_default();
    let text = |key: &str| arguments[key].as_str().unwrap_or_default();
    match kinds::of(&call.name).nature {
        _ if call.name == "run_command" => true,
        // Что сервер на самом деле сделал, видно только ему.
        _ if foreign::named(&call.name) => true,
        Nature::Inputs if call.name == BROWSER => ["click", "type", "key"].contains(&text("do")),
        Nature::Inputs => call.name != "scroll",
        _ => false,
    }
}

/// Команды и нажатия из этой задачи. Их результат остаётся.
pub fn lasting(messages: &[ChatMessage]) -> Vec<&str> {
    let mut titles = Vec::new();
    for result in messages.iter().filter(|m| !m.looked).filter_map(|m| m.tool.as_ref()) {
        let mut calls = messages.iter().flat_map(|m| &m.calls);
        let call = calls.find(|call| call.id == result.call_id);
        if result.outcome == Outcome::Ok && call.is_some_and(acts) && !titles.contains(&result.title.as_str()) {
            titles.push(result.title.as_str());
        }
    }
    titles
}

/// Последняя задача, после которой ещё есть что вернуть.
pub(super) fn latest(chat: &ChatThread, env: &Env) -> Result<Tool> {
    let journal = &env.store.journal;
    let last = journal.latest(&chat.id);
    // Просят вернуть последнее. Вместо стёртого насовсем нельзя молча вернуть правку постарше.
    if let Some(task) = journal.erased(&chat.id).filter(|task| last.is_none_or(|last| last < *task))
        && let Some(outlook) = journal.outlook(&chat.id, task)
    {
        let older = if last.is_some() { "Более ранние правки возвращает кнопка под своей просьбой" } else { "" };
        bail!("{}{older}", gone(&outlook.erased));
    }
    aim(chat, env, last.context(NOTHING)?)
}

fn gone(erased: &[PathBuf]) -> String {
    list("Стёрто мимо корзины, вернуть нельзя:", erased.iter().map(|path| path.display().to_string()))
}

fn aim(chat: &ChatThread, env: &Env, task: i64) -> Result<Tool> {
    let outlook = env.store.journal.outlook(&chat.id, task).context(NOTHING)?;
    ensure!(!outlook.files.is_empty(), NOTHING);
    let files: Vec<_> = outlook.files.iter().map(|(path, fate)| tell(path, *fate)).collect();
    Ok(Tool::Undo { task, about: outlook.about, files: files.join("\n") })
}

fn tell(path: &Path, fate: Fate) -> String {
    let what = match fate {
        Fate::Rewritten => "прежнее содержимое",
        Fate::Returned => "удалённое снова на месте",
        Fate::Moved => "снова на прежнем месте",
        Fate::Binned => "в корзину, раньше его не было",
    };
    format!("{}: {what}", path.display())
}

fn list(title: &str, lines: impl Iterator<Item = String>) -> String {
    let lines: String = lines.map(|line| format!("\n- {line}")).collect();
    if lines.is_empty() { lines } else { format!("{title}{lines}\n") }
}

fn told(outlook: &Outlook, report: &Report, lasting: &[String]) -> String {
    let title = format!("Вернул, как было до просьбы «{}»:", outlook.about);
    let mut text = list(&title, report.files.iter().map(|(path, fate)| tell(path, *fate)));
    if report.files.is_empty() && report.kept.is_empty() {
        text = "Файлы и так такие, какими были раньше.\n".into();
    }
    text += &list("Не вернул:", report.kept.iter().map(|(path, why)| format!("{}: {why}", path.display())));
    text += &gone(&outlook.erased);
    let title = "Команды и действия в окнах, на сайтах и через серверы отменить нельзя, их результат остался:";
    text += &list(title, lasting.iter().cloned());
    text.trim_end().to_owned()
}

const FEW: usize = 5;

/// Сам возврат. Выполняется не в потоке помощника: файлы бывают большими.
pub(super) fn job(
    chat: &ChatThread,
    env: &Env,
    task: i64,
) -> impl FnOnce(&AtomicBool) -> Result<Output> + Send + use<> {
    let (journal, id) = (env.store.journal.clone(), chat.id.clone());
    let acts = lasting(span(&chat.messages, task));
    let mut kept: Vec<_> = acts.iter().take(FEW).map(|title| (*title).to_owned()).collect();
    if acts.len() > FEW {
        kept.push(format!("и ещё {}", acts.len() - FEW));
    }
    move |_| {
        let outlook = journal.outlook(&id, task).unwrap_or_default();
        let report = journal.revert(&id, task)?;
        Ok(Output { settled: report.kept.is_empty(), ..Output::text(told(&outlook, &report, &kept)) })
    }
}

impl Agent {
    /// Кнопка под задачей. В чате это выглядит как обычная просьба, но модель для неё не нужна.
    pub fn undo(&mut self, chat: &mut ChatThread, env: &Env, task: i64) -> Result<()> {
        let tool = aim(chat, env, task)?;
        let text = match &tool {
            Tool::Undo { about, .. } if env.store.journal.latest(&chat.id) != Some(task) => {
                format!("Верни, как было до просьбы «{about}»")
            }
            _ => "Верни как было".into(),
        };
        chat.push(ChatMessage::new(Role::User, text));
        self.chat_id = chat.id.clone();
        self.stopped = false;
        self.turn = Turn { started: Some(Instant::now()), alone: true, ..Turn::default() };
        self.pose(chat, UNDO, "{}".into());
        self.run(chat, env, tool);
        Ok(())
    }

    pub(super) fn conclude(&mut self, chat: &mut ChatThread) {
        let said = chat.messages.last().map(|message| message.content.clone());
        let mut answer = ChatMessage::new(Role::Assistant, said.unwrap_or_default());
        answer.took = self.turn.started.map_or(0., |start| start.elapsed().as_secs_f32());
        chat.push(answer);
        self.finish(chat, None);
    }
}
