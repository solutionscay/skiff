//! What this client keeps for itself between runs, as the desktop app keeps
//! it in its web view's local storage: the agent name lists, the side
//! panel's view, the avatar finish. One TOML file in the client's own state
//! folder. It is no Skiff setting: no daemon and no Host reads it.
use std::{fs, io::ErrorKind, path::PathBuf};

use anyhow::{Context, Result};
use toml_edit::DocumentMut;

fn file() -> Result<PathBuf> {
    let dir = dirs::state_dir().or_else(dirs::data_local_dir).context("no state folder")?;
    Ok(dir.join("skiff-gpui").join("local.toml"))
}

fn read(path: &std::path::Path) -> Result<DocumentMut> {
    match fs::read_to_string(path) {
        Ok(text) => text.parse().with_context(|| format!("parse {}", path.display())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(DocumentMut::new()),
        Err(e) => Err(e).with_context(|| format!("read {}", path.display())),
    }
}

/// The stored text of `key`.
pub fn get(key: &str) -> Option<String> {
    match file().and_then(|path| read(&path)) {
        Ok(doc) => doc.get(key)?.as_str().map(str::to_owned),
        Err(e) => {
            eprintln!("skiff-gpui: {e:#}");
            None
        }
    }
}

/// Stores `value`, or forgets `key` when it is `None`.
pub fn set(key: &str, value: Option<&str>) {
    if let Err(e) = try_set(key, value) {
        eprintln!("skiff-gpui: save {key}: {e:#}");
    }
}

pub fn try_set(key: &str, value: Option<&str>) -> Result<()> {
    update(key, |_| Ok(value.map(str::to_owned)))
}

/// Lock a stable sibling because write_atomic replaces the data file.
/// Read after taking the lock, including for edits within a stored map.
fn update(key: &str, change: impl FnOnce(Option<&str>) -> Result<Option<String>>) -> Result<()> {
    let path = file()?;
    fs::create_dir_all(path.parent().context("no state folder")?)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("toml.lock"))?;
    lock.lock()?;
    let mut doc = read(&path)?;
    let old = doc.get(key).map(|item| {
        item.as_str().with_context(|| format!("{}: {key} is not text", path.display()))
    }).transpose()?;
    let value = change(old)?;
    if value.as_deref() == old {
        return Ok(());
    }
    match value {
        Some(v) => doc[key] = toml_edit::value(v),
        None => {
            doc.remove(key);
        }
    }
    skiff_core::config::write_atomic(&path, &doc.to_string())
}

/// Other windows can change another pane between this window's startup and zoom.
pub fn set_pane_font(id: &str, offset: Option<i8>) -> Result<()> {
    update("pane_fonts", |text| {
        let mut fonts: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(text.unwrap_or("{}"))?;
        match offset {
            Some(value) => {
                fonts.insert(id.to_owned(), value.into());
            }
            None => {
                fonts.remove(id);
            }
        }
        Ok(Some(serde_json::to_string(&fonts)?))
    })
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
