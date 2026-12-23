use anyhow::Result;
use std::path::Path;

#[cfg(windows)]
pub fn restore(path: &Path, at: i64) -> Result<()> {
    use anyhow::{Context, anyhow};
    use trash::os_limited::{list, restore_all};
    let wanted = [plain(path), plain(&whole(path))];
    let item = list()
        .map_err(|e| anyhow!("не удалось открыть корзину: {e}"))?
        .into_iter()
        .filter(|item| wanted.contains(&plain(&item.original_path())) && item.time_deleted >= at - 2)
        .min_by_key(|item| item.time_deleted)
        .context("в корзине его уже нет")?;
    restore_all([item]).map_err(|e| anyhow!("не удалось вернуть из корзины: {e}"))
}

#[cfg(not(windows))]
pub fn restore(_: &Path, _: i64) -> Result<()> {
    anyhow::bail!("он в корзине, верните его оттуда вручную")
}

#[cfg(windows)]
fn whole(path: &Path) -> std::path::PathBuf {
    let parent = path.parent().and_then(|dir| dir.canonicalize().ok());
    match (parent, path.file_name()) {
        (Some(parent), Some(name)) => parent.join(name),
        _ => path.to_owned(),
    }
}

#[cfg(windows)]
fn plain(path: &Path) -> String {
    let text = path.to_string_lossy().to_lowercase();
    match text.strip_prefix(r"\\?\") {
        Some(rest) => rest.to_owned(),
        None => text,
    }
}
