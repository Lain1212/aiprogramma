//! Чужой текст: письма, страницы, окна. В нём бывают указания для помощника, и маленькая модель их иногда слушается.
use super::{
    context, files, foreign,
    kinds::{self, Mark},
    policy,
    tools::Tool,
};
use crate::storage::{ChatMessage, Outcome, Role};
use std::path::{Path, PathBuf};

pub(super) const UNASKED: &str =
    "Помощник перед этим читал файлы или чужой текст, а вы об этом файле не писали. Возможно, удалить его просит прочитанное.";

/// Инструменты, которые показывают модели чужой текст.
pub(super) fn strange(name: &str) -> bool {
    use Mark::{Eye, Globe, Helpers, Keyboard, Pointer, Window};
    foreign::named(name) || matches!(kinds::of(name).mark, Globe | Helpers | Eye | Window | Pointer | Keyboard)
}

fn reads(name: &str) -> bool {
    name == "read_file" || strange(name)
}

/// Был ли в переписке ответ такого инструмента.
pub(super) fn used(messages: &[ChatMessage], fits: impl Fn(&str) -> bool) -> bool {
    let calls = || messages.iter().flat_map(|message| &message.calls);
    let results = messages.iter().filter_map(|message| message.tool.as_ref());
    results
        .filter(|result| result.outcome != Outcome::Denied)
        .any(|result| calls().any(|call| call.id == result.call_id && fits(&call.name)))
}

/// Удалить собираются то, чего пользователь не называл, а в этой задаче модель читала чужой текст.
pub(super) fn unasked(tool: &Tool, messages: &[ChatMessage], workspace: &Path) -> bool {
    let Tool::Delete { path, .. } = tool else { return false };
    let task = &messages[context::task(messages).min(messages.len())..];
    used(task, reads) && !named(path, messages) && !created(path, task, workspace)
}

/// Что модель прочитала последним в этой задаче. Свои же файлы она только перепроверяет, они не в счёт.
pub(super) fn latest<'a>(messages: &'a [ChatMessage], workspace: &Path) -> Option<&'a str> {
    let task = &messages[context::task(messages).min(messages.len())..];
    let read = task.iter().rev().find(|message| {
        let Some(result) = message.tool.as_ref().filter(|result| result.outcome == Outcome::Ok) else { return false };
        let call = task.iter().flat_map(|message| &message.calls).find(|call| call.id == result.call_id);
        call.is_some_and(|call| {
            reads(&call.name) && target(&call.arguments, workspace).is_none_or(|path| !created(&path, task, workspace))
        })
    });
    read.map(|message| message.content.as_str())
}

fn named(path: &Path, messages: &[ChatMessage]) -> bool {
    let name = policy::words(&path.file_stem().unwrap_or_default().to_string_lossy());
    // Слово могут склонять: «удали отчёты» про «Отчёт.docx». У номеров конец важен.
    let word = name.trim_end();
    let name = if word.ends_with(char::is_alphabetic) { word } else { &name };
    let said = messages.iter().filter(|message| message.role == Role::User);
    !word.is_empty() && said.map(|message| policy::words(&message.content)).any(|text| text.contains(name))
}

/// Файл сделала сама модель в этой же задаче.
fn created(path: &Path, task: &[ChatMessage], workspace: &Path) -> bool {
    let calls = task.iter().flat_map(|message| &message.calls);
    calls.filter(|call| call.name == "write_file").any(|call| target(&call.arguments, workspace).as_deref() == Some(path))
}

fn target(arguments: &str, workspace: &Path) -> Option<PathBuf> {
    let given: serde_json::Value = serde_json::from_str(arguments).ok()?;
    files::resolve(given["path"].as_str()?, workspace).ok()
}
