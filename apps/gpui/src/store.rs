//! What this client keeps for itself between runs, as the desktop app keeps
//! it in its web view's local storage: the agent name lists, the side
//! panel's view, the avatar finish. One TOML file in the client's own state
//! folder. It is no Skiff setting: no daemon and no Host reads it.
use std::path::PathBuf;

fn file() -> Option<PathBuf> {
    Some(dirs::state_dir()?.join("skiff-gpui").join("local.toml"))
}

/// The stored text of `key`.
pub fn get(key: &str) -> Option<String> {
    let text = std::fs::read_to_string(file()?).ok()?;
    let doc = text.parse::<toml_edit::DocumentMut>().ok()?;
    doc.get(key)?.as_str().map(str::to_owned)
}

/// Stores `value`, or forgets `key` when it is `None`.
pub fn set(key: &str, value: Option<&str>) {
    let Some(path) = file() else { return };
    let mut doc = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| t.parse::<toml_edit::DocumentMut>().ok())
        .unwrap_or_default();
    match value {
        Some(v) => doc[key] = toml_edit::value(v),
        None => {
            doc.remove(key);
        }
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, doc.to_string());
}

/// A stored list, one item for each line.
pub fn lines(key: &str) -> Option<Vec<String>> {
    let items: Vec<String> = get(key)?
        .lines()
        .map(|l| l.trim().to_owned())
        .filter(|l| !l.is_empty())
        .collect();
    (!items.is_empty()).then_some(items)
}
