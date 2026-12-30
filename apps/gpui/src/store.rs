//! What this client keeps for itself between runs, as the desktop app keeps
//! it in its web view's local storage: the agent name lists, the side
//! panel's view, the avatar finish. One TOML file in the client's own state
//! folder. It is no Skiff setting: no daemon and no Host reads it.
use std::{fs, io::ErrorKind, os::unix::fs::DirBuilderExt, path::PathBuf, sync::OnceLock};

use anyhow::{Context, Result};
use toml_edit::DocumentMut;

fn file() -> Result<PathBuf> {
    // Match launch::prepare on Linux and use Application Support on macOS.
    let dir = dirs::state_dir()
        .or_else(dirs::data_local_dir)
        .context("no state folder")?;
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

// All windows in this client share one writer and one pending choice.
static SIDEBAR: OnceLock<async_channel::Sender<bool>> = OnceLock::new();

pub fn start_sidebar_writer(cx: &gpui::App) {
    let (tx, rx) = async_channel::bounded::<bool>(1);
    let worker = std::thread::Builder::new()
        .name("sidebar-view".into())
        .spawn(move || {
            while let Ok(on) = rx.recv_blocking() {
                if let Err(e) = update("sidebar_view", |_| {
                    // A newer choice may have arrived while waiting for the file lock.
                    let latest = rx.try_recv().unwrap_or(on);
                    Ok(latest.then(|| "skippers".to_owned()))
                }) {
                    eprintln!("skiff-gpui: save sidebar_view: {e:#}");
                }
            }
        });
    let mut worker = match worker {
        Ok(handle) => Some(handle),
        Err(e) => {
            eprintln!("skiff-gpui: start sidebar writer: {e}");
            return;
        }
    };
    SIDEBAR.set(tx.clone()).expect("one sidebar writer per client");
    cx.on_app_quit(move |_| {
        // Drain before GPUI starts the timeout for asynchronous quit handlers.
        if let Some(handle) = worker.take() {
            tx.close();
            if handle.join().is_err() {
                eprintln!("skiff-gpui: sidebar writer panicked");
            }
        }
        std::future::ready(())
    })
    .detach();
}

pub fn save_sidebar_view(on: bool) {
    if !SIDEBAR.get().is_some_and(|tx| tx.force_send(on).is_ok()) {
        eprintln!("skiff-gpui: save sidebar_view: writer unavailable");
    }
}

/// A read-only store can still supply an owner. On first use, check again
/// under the preference lock in case another window saved its ID first.
pub fn peek_owner(generate: impl FnOnce() -> String) -> String {
    const KEY: &str = "peek_owner";
    if let Some(id) = get(KEY).filter(|id| !id.trim().is_empty()) {
        return id;
    }
    let mut id = generate();
    if let Err(e) = update(KEY, |old| {
        if let Some(saved) = old.filter(|s| !s.trim().is_empty()) {
            id = saved.to_owned();
        }
        Ok(Some(id.clone()))
    }) {
        eprintln!("skiff-gpui: save {KEY}: {e:#}");
    }
    id
}

/// Lock a stable sibling because write_atomic replaces the data file.
/// Read after taking the lock, including for edits within a stored map.
pub(crate) fn update(key: &str, change: impl FnOnce(Option<&str>) -> Result<Option<String>>) -> Result<()> {
    let path = file()?;
    // Live mode can create this folder before the private socket starts using it.
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path.parent().context("no state folder")?)?;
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
