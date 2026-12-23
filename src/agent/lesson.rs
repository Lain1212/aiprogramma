//! «Запомни, как это делать»: навык из слов модели и вызовов, которые сработали.
use super::{
    Env,
    clean::clean,
    foreign,
    kinds::{self, BROWSER, LEARN},
    tools::Tool,
    undo::begins,
};
use crate::{
    plugins::{self, own::{self, Recipe}},
    storage::{ChatMessage, ChatThread, Outcome, ToolCall},
};
use anyhow::{Result, ensure};
use serde_json::Value;
use std::path::Path;

/// Сколько знаков отводится словам модели, одному скрипту и всем вызовам вместе.
const STEPS: usize = 5_000;
const SCRIPT: usize = 2_500;
const CALLS: usize = 4_000;
/// Столько задач назад ищется то, что просят запомнить: между ними могло быть просто «спасибо».
const BACK: usize = 5;
const SCRIPTS: [&str; 12] =
    ["bas", "bat", "cmd", "js", "ps1", "py", "rb", "sh", "sql", "ts", "vba", "vbs"];
const WORKED: &str = "## Что сработало";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lesson {
    pub name: String,
    pub recipe: Recipe,
    /// Прежний навык с тем же именем.
    pub old: Option<Recipe>,
}

pub fn shown(recipe: &Recipe) -> String {
    format!("Когда применять: {}\n\n{}", recipe.about, recipe.text)
}

/// Дополняет слова модели проверенными вызовами. Получается ровно то, что увидит пользователь.
pub(super) fn compose(draft: Lesson, chat: &ChatThread, env: &Env) -> Result<Tool> {
    let name = plugins::slug(&draft.name);
    ensure!(!name.is_empty(), "Назови навык словами, например: отчёт за неделю");
    let root = env.store.skills();
    let taken = env.skills.iter().any(|skill| skill.name == name && !skill.path.starts_with(&root));
    ensure!(!taken, "Навык «{name}» уже есть в плагине. Выбери другое название");
    let mut text = clean(draft.recipe.text.trim());
    let long = text.chars().count() > STEPS;
    ensure!(!long, "Слишком длинно. Уложись в {STEPS} знаков: только шаги и важные мелочи");
    let old = own::recipe(&root, &name).ok();
    let proofs = proofs(&chat.messages);
    if !proofs.is_empty() {
        text += &format!(
            "\n\n{WORKED}\n\nВызовы из удачной задачи. Имена, даты и папки подставляй свои, \
             ~ — личная папка пользователя.\n\n{}",
            proofs.join("\n")
        );
    } else if let Some((_, known)) = old.as_ref().and_then(|old| old.text.split_once(WORKED)) {
        text += &format!("\n\n{WORKED}{known}");
    }
    let recipe = Recipe { about: plugins::tidy(&clean(&draft.recipe.about), own::ABOUT), text };
    Ok(Tool::Learn(Box::new(Lesson { name, recipe, old })))
}

impl Lesson {
    pub(super) fn keep(&self, root: &Path) -> Result<String> {
        own::keep(root, &self.name, &self.recipe)?;
        own::switch(root, &self.name, true)?;
        Ok(format!(
            "Навык «{0}» сохранён. В новых чатах он есть сразу, а здесь пользователь может вызвать его как /{0}",
            self.name
        ))
    }
}

fn proofs(messages: &[ChatMessage]) -> Vec<String> {
    let mut end = messages.len();
    for _ in 0..BACK {
        let Some(start) = messages[..end].iter().rposition(begins) else { break };
        let found = worked(&messages[start..end]);
        if !found.is_empty() {
            return found;
        }
        end = start;
    }
    Vec::new()
}

/// Последние удачные вызовы задачи. Первые попытки, если места мало, не так важны.
fn worked(messages: &[ChatMessage]) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut room = CALLS;
    for (call, title) in done(messages).rev() {
        let Some(proof) = proof(call, title).map(|proof| clean(&proof)) else { continue };
        if found.contains(&proof) {
            continue;
        }
        let Some(left) = room.checked_sub(proof.chars().count()) else { break };
        room = left;
        found.push(proof);
    }
    found.reverse();
    found
}

fn done(messages: &[ChatMessage]) -> impl DoubleEndedIterator<Item = (&ToolCall, &str)> {
    let results = messages.iter().filter_map(|message| message.tool.as_ref());
    results.filter(|result| result.outcome == Outcome::Ok).filter_map(move |result| {
        let mut calls = messages.iter().flat_map(|message| &message.calls);
        let call = calls.find(|call| call.id == result.call_id)?;
        Some((call, result.title.as_str()))
    })
}

/// Есть ли в задаче чему учиться.
pub fn worthy(messages: &[ChatMessage]) -> bool {
    let learned = done(messages).any(|(call, _)| call.name == LEARN);
    !learned && done(messages).filter(|(call, title)| proof(call, title).is_some()).count() > 1
}

/// Как этот вызов записать в навык. `None` — повторять его незачем.
fn proof(call: &ToolCall, title: &str) -> Option<String> {
    let arguments: Value = serde_json::from_str(&call.arguments).unwrap_or_default();
    let text = |key: &str| arguments[key].as_str().unwrap_or_default().trim();
    let name = kinds::of(&call.name).name;
    let one = |what: &str| format!("- {name}: {what}");
    Some(match name {
        "run_command" => block(name, text("command")),
        "write_file" => {
            let (path, content) = (text("path"), text("content"));
            let kind = Path::new(path).extension().map(|kind| kind.to_string_lossy().to_lowercase());
            let script = kind.is_some_and(|kind| SCRIPTS.contains(&kind.as_str()));
            match script && content.chars().count() <= SCRIPT {
                true => block(&format!("{name}, {path}"), content),
                false => one(path),
            }
        }
        "read_file" | "edit_file" | "delete_path" => one(text("path")),
        "move_path" => one(&format!("{} → {}", text("from"), text("to"))),
        "web_search" | "play_video" => one(text("query")),
        "open_page" | "open_site" => one(text("url")),
        "open_app" => one([text("path"), text("name")].into_iter().find(|given| !given.is_empty()).unwrap_or_default()),
        "window" => one(&format!("{} {}", text("do"), text("name"))),
        "press_key" => one(text("key")),
        // Что именно вводили, бывает личным.
        "type_text" => one("свой текст"),
        BROWSER => match text("do") {
            "open" => one(&format!("open {}", text("text"))),
            "type" => one(&format!("type в {}", title.split_once("» в ").map_or("поле", |(_, field)| field))),
            "click" | "key" => one(&format!("{} · {title}", text("do"))),
            _ => return None,
        },
        _ if foreign::named(&call.name) => format!("- {} {}", call.name, crate::text::clip(&call.arguments, SCRIPT)),
        _ => return None,
    })
}

fn block(title: &str, text: &str) -> String {
    let fence = if text.contains("```") { "````" } else { "```" };
    format!("- {title}:\n{fence}\n{text}\n{fence}")
}
