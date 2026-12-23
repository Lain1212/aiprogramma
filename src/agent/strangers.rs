//! Чужой текст: письма, страницы, окна. В нём бывают указания для помощника, и маленькая модель их иногда слушается.
use super::{
    context, foreign,
    kinds::{self, Mark},
    policy,
    tools::Tool,
};
use crate::storage::{ChatMessage, Outcome, Role};
use std::path::Path;

pub(super) const UNASKED: &str =
    "Помощник перед этим читал файлы или чужой текст, а вы об этом файле не писали. Возможно, удалить его просит прочитанное.";

/// Инструменты, которые показывают модели чужой текст.
pub(super) fn strange(name: &str) -> bool {
    use Mark::{Eye, Globe, Helpers, Keyboard, Pointer, Window};
    foreign::named(name) || matches!(kinds::of(name).mark, Globe | Helpers | Eye | Window | Pointer | Keyboard)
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
pub(super) fn unasked(tool: &Tool, messages: &[ChatMessage]) -> bool {
    let Tool::Delete { path, .. } = tool else { return false };
    let task = &messages[context::task(messages).min(messages.len())..];
    used(task, |name| name == "read_file" || strange(name)) && !named(path, messages) && !created(path, task)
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
fn created(path: &Path, task: &[ChatMessage]) -> bool {
    let same = |raw: &str| Path::new(raw.trim()).file_name().is_some_and(|name| Some(name) == path.file_name());
    let written = |arguments: &str| {
        let given: serde_json::Value = serde_json::from_str(arguments).unwrap_or_default();
        given["path"].as_str().is_some_and(same)
    };
    task.iter().flat_map(|message| &message.calls).any(|call| call.name == "write_file" && written(&call.arguments))
}
