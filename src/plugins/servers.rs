//! Серверы MCP внутри плагинов. Здесь их только находят: запускать ли, решает пользователь.
use super::{FILES, Plugin, text, walk};
use crate::mcp::Found;
use serde_json::{Value, json};
use std::path::{Component, Path, PathBuf};

pub fn servers(plugins: &[Plugin], root: &Path) -> Vec<Found> {
    let on = plugins.iter().filter(|plugin| plugin.on);
    let each = on.flat_map(|plugin| {
        let found = find(&root.join(&plugin.id).join(FILES)).into_iter();
        found.map(|(root, text)| Found { plugin: plugin.id.clone(), title: plugin.name.clone(), root, text })
    });
    each.collect()
}

/// Папки, для которых написаны настройки, и сами настройки.
pub(super) fn find(files: &Path) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    for path in walk(files) {
        let Some(dir) = path.parent() else { continue };
        if path.ends_with(".mcp.json") {
            found.extend(text(&path).ok().map(|text| (dir.to_owned(), text)));
        } else if path.ends_with(".claude-plugin/plugin.json")
            && let Some(root) = dir.parent()
        {
            let card: Value = text(&path).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
            let listed = match &card["mcpServers"] {
                Value::Array(items) => items.as_slice(),
                one => std::slice::from_ref(one),
            };
            found.extend(listed.iter().filter_map(|item| settings(root, item)).map(|text| (root.to_owned(), text)));
        }
    }
    let mut unique: Vec<(PathBuf, String)> = Vec::new();
    for one in found {
        if !unique.contains(&one) {
            unique.push(one);
        }
    }
    unique
}

/// В описании плагина лежат либо сами настройки, либо путь к ним внутри плагина.
fn settings(root: &Path, item: &Value) -> Option<String> {
    let Some(path) = item.as_str().map(Path::new) else {
        return item.is_object().then(|| json!({"mcpServers":item}).to_string());
    };
    let own = path.components().all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
    text(&root.join(path)).ok().filter(|_| own)
}
