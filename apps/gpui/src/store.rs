//! What this client keeps for itself between runs, as the desktop app keeps
//! it in its web view's local storage: the agent name lists, the side
//! panel's view, the avatar finish. One TOML file in the client's own state
//! folder. It is no Skiff setting: no daemon and no Host reads it.
use std::{
    collections::HashMap,
    fs,
    io::ErrorKind,
    os::unix::fs::DirBuilderExt,
    path::PathBuf,
    sync::{LazyLock, Mutex, OnceLock},
};

use anyhow::{Context, Result};
use tokio::sync::oneshot;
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

// These keys can be requested while building a frame. Warm them before
// opening the window and refresh them with the workspace menu.
fn rendered(key: &str) -> bool {
    matches!(
        key,
        "skipper_pins" | "skiff.skippers.avatars" | "workspaces_recent"
            | "desktop_update_checks" | "desktop_update_downloads"
    ) || key.starts_with("skiff.place.")
        || key.starts_with("skiff.mission.panel.")
}

#[derive(Default)]
struct Cache {
    generation: u64,
    recent_changed: bool,
    values: HashMap<String, String>,
}

static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Default::default);

pub fn refresh() -> bool {
    let generation = CACHE.lock().unwrap().generation;
    let doc = match file().and_then(|path| read(&path)) {
        Ok(doc) => doc,
        Err(e) => {
            eprintln!("skiff-gpui: {e:#}");
            return false;
        }
    };
    let values = doc
        .iter()
        .filter(|(key, _)| rendered(key))
        .filter_map(|(key, item)| Some((key.to_owned(), item.as_str()?.to_owned())))
        .collect::<HashMap<_, _>>();
    let mut cache = CACHE.lock().unwrap();
    if cache.generation != generation {
        return false;
    }
    let changed = std::mem::take(&mut cache.recent_changed)
        || cache.values.get("workspaces_recent") != values.get("workspaces_recent");
    cache.values = values;
    changed
}

/// The stored text of `key`.
pub fn get(key: &str) -> Option<String> {
    if rendered(key) {
        if let Some(value) = PENDING.lock().unwrap().get(key) {
            return value.clone();
        }
        return CACHE.lock().unwrap().values.get(key).cloned();
    }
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

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
pub(crate) struct Writer(OnceLock<async_channel::Sender<Job>>);

impl Writer {
    pub(crate) fn start(&'static self, name: &'static str, cx: &gpui::App) {
        let (tx, rx) = async_channel::unbounded::<Job>();
        let worker = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                while let Ok(job) = rx.recv_blocking() {
                    job();
                }
            });
        let mut worker = match worker {
            Ok(handle) => Some(handle),
            Err(e) => {
                eprintln!("skiff-gpui: start {name}: {e}");
                return;
            }
        };
        assert!(self.0.set(tx.clone()).is_ok());
        cx.on_app_quit(move |_| {
            // Drain before GPUI starts its timeout for asynchronous quit handlers.
            if let Some(handle) = worker.take() {
                tx.close();
                if handle.join().is_err() {
                    eprintln!("skiff-gpui: {name} panicked");
                }
            }
            std::future::ready(())
        })
        .detach();
    }

    pub(crate) fn submit(&self, job: impl FnOnce() + Send + 'static) -> bool {
        self.0
            .get()
            .is_some_and(|tx| tx.try_send(Box::new(job)).is_ok())
    }

    /// The writer owns the job until it finishes. Dropping the receiver
    /// only discards the reply. A rejected job closes its channel.
    pub(crate) fn with_reply<T: Send + 'static>(
        &self,
        name: &'static str,
        job: impl FnOnce(oneshot::Sender<T>) + Send + 'static,
    ) -> oneshot::Receiver<T> {
        let (tx, rx) = oneshot::channel();
        if !self.submit(move || job(tx)) {
            eprintln!("skiff-gpui: {name} writer unavailable");
        }
        rx
    }
}

pub(crate) static PREFERENCES: LazyLock<Writer> = LazyLock::new(Writer::default);
pub(crate) static DOCUMENTS: LazyLock<Writer> = LazyLock::new(Writer::default);
// client.toml has its own lock, independent of local.toml and workspace files.
pub(crate) static THEMES: LazyLock<Writer> = LazyLock::new(Writer::default);
type Choices = HashMap<String, Option<String>>;
static PENDING: LazyLock<Mutex<Choices>> = LazyLock::new(Default::default);

pub fn start_writers(cx: &gpui::App) {
    PREFERENCES.start("preferences", cx);
    DOCUMENTS.start("documents", cx);
    THEMES.start("themes", cx);
}

/// Only whole-value assignments can replace a pending edit. Map edits still
/// read the latest file under its sibling lock.
pub fn queue(key: String, value: Option<String>) {
    let mut pending = PENDING.lock().unwrap();
    if pending.insert(key.clone(), value).is_some() {
        return;
    }
    let name = key.clone();
    if !PREFERENCES.submit(move || {
        let mut taken = false;
        let result = update(&name, |_| {
            // Include replacements made while waiting for the file lock.
            taken = true;
            Ok(PENDING.lock().unwrap().remove(&name).unwrap())
        });
        if let Err(e) = result {
            if !taken {
                PENDING.lock().unwrap().remove(&name);
            }
            eprintln!("skiff-gpui: save {name}: {e:#}");
        }
    }) {
        pending.remove(&key);
        eprintln!("skiff-gpui: save {key}: writer unavailable");
    }
}

pub fn save_sidebar_view(on: bool) {
    queue("sidebar_view".into(), on.then(|| "skippers".into()));
}

/// Apply each addition and removal to the latest list from all windows.
pub fn recent(path: String, open: bool) {
    if !PREFERENCES.submit(move || {
        if let Err(e) = update("workspaces_recent", |old| {
            let mut paths: Vec<_> = old
                .unwrap_or_default()
                .lines()
                .map(str::trim)
                .filter(|p| !p.is_empty() && *p != path)
                .collect();
            if open {
                paths.insert(0, &path);
                paths.truncate(8);
            }
            Ok(Some(paths.join("\n")))
        }) {
            eprintln!("skiff-gpui: save workspaces_recent: {e:#}");
        }
    }) {
        eprintln!("skiff-gpui: save workspaces_recent: writer unavailable");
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
    if value.as_deref() != old {
        match &value {
            Some(v) => doc[key] = toml_edit::value(v.as_str()),
            None => {
                doc.remove(key);
            }
        }
        skiff_core::config::write_atomic(&path, &doc.to_string())?;
    }
    if rendered(key) {
        let mut cache = CACHE.lock().unwrap();
        cache.generation += 1;
        cache.recent_changed |= key == "workspaces_recent";
        match value {
            Some(v) => cache.values.insert(key.to_owned(), v),
            None => cache.values.remove(key),
        };
    }
    Ok(())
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
