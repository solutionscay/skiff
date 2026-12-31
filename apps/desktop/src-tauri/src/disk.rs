//! Settings › Disk use. The tree, the rule and the flush live in
//! `skiff_client::disk`; this reads the folder, the ledger and the daemon's
//! sessions for them. This computer only, also while the window shows a
//! remote Host: a Host's own disk use needs a Host op (v2 follow-up).

use serde::Serialize;
use skiff_client::{
    disk::{self, Expected, Flushed},
    ledger, skipper,
};
use skiff_core::{config, session::SessionInfo};
use tauri::{ipc::Channel, AppHandle, Emitter};
use crate::routes::Routed;

use crate::{commands::Opened, connection::HostState};

/// The tree, with the stores Skiff keeps beside it (#307): the ledger, and
/// the session log and event log that skiffd writes.
#[derive(Serialize)]
pub struct Usage {
    #[serde(flatten)]
    usage: disk::Usage,
    /// The folder with `~` for home.
    shown: String,
    cache_days: u32,
    /// `None`: no ledger yet.
    ledger: Option<Ledger>,
    stores: skiff_host_api::HostDiskStores,
    /// The tree's paths of the Skipper folders whose project or fleet is not
    /// in this computer's projects: `projects/<name>`, `fleets/<name>`.
    gone: Vec<String>,
}

/// The ledger: its size with its `-wal` and `-shm` files, its rows by their
/// work, and the auto prune's age (`0`: keep all). `error`: it cannot be read.
#[derive(Serialize)]
pub struct Ledger {
    bytes: u64,
    open: u64,
    closed: u64,
    days: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

/// The ledger's row of Disk use. `None` without a ledger file.
fn ledger_store(file: &std::path::Path) -> Option<Ledger> {
    if !file.is_file() {
        return None;
    }
    let days = config::load().map(|c| c.skiff_agent.ledger_days()).unwrap_or(0);
    let bytes = skiff_client::stores::size_on_disk(file);
    Some(match ledger::work_counts(file) {
        Ok((open, closed)) => Ledger { bytes, open, closed, days, error: None },
        Err(e) => Ledger { bytes, open: 0, closed: 0, days, error: Some(format!("{e:#}")) },
    })
}

/// This computer's sessions, on the open connection. `None` when the daemon
/// does not answer, or while a remote Host is shown: its sessions are not
/// this computer's. Never starts a daemon.
async fn sessions(app: &HostState) -> Option<Vec<SessionInfo>> {
    if app.remote() {
        return None;
    }
    let c = app.live_session().await?;
    skiff_client::host::local::legacy_inventory(&c).await.ok()
}

/// The folder, its cache and the ledger. Makes the folder when it is missing.
type Places = (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf, u32);

fn places() -> anyhow::Result<Places> {
    let cfg = config::load()?;
    let folder = skipper::make_folder(&cfg)?;
    Ok((folder.clone(), skipper::cache_dir(&cfg)?, ledger::path()?, cfg.skiff_agent.cache_days()))
}

/// The folder with `~` for home.
fn shown(folder: &std::path::Path) -> String {
    let home = skipper::home().ok();
    match home.as_deref().and_then(|h| folder.strip_prefix(h).ok()) {
        Some(rel) if rel.as_os_str().is_empty() => "~".to_string(),
        Some(rel) => format!("~/{}", rel.display()),
        None => folder.display().to_string(),
    }
}

fn count(sessions: Option<Vec<SessionInfo>>, places: Places, stores: skiff_host_api::HostDiskStores, progress: &disk::Progress) -> Usage {
    let (folder, cache, ledger, cache_days) = places;
    let usage = disk::usage(&folder, &cache, &ledger, sessions.as_deref(), &skiff_core::state::socket(), progress);
    let shown = shown(&usage.folder);
    let gone = config::load().map(|cfg| skipper::gone_folders(&cfg)).unwrap_or_default();
    Usage { usage, shown, cache_days, ledger: ledger_store(&ledger), stores, gone }
}

/// The count's running totals, sent while it runs.
#[derive(Serialize)]
pub struct Counting {
    /// The folder with `~` for home.
    shown: String,
    #[serde(flatten)]
    counted: disk::Counted,
}

/// How often the page gets the running totals.
const TICK: std::time::Duration = std::time::Duration::from_millis(150);

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

/// The tree. `on_progress` gets the running totals at once and then each
/// [`TICK`] until the tree is sent.
#[tauri::command]
pub async fn disk_usage(app: Routed, on_progress: Channel<Counting>) -> Result<serde_json::Value, String> {
    if app.remote() {
        let usage = crate::connection::data_read(&app, |c| async move { skiff_client::host::data::cache_use(&c).await }).await?;
        // A Host from before `disk_use@1` has no stores to show: its page shows the cache only.
        let stores = crate::connection::data_read(&app, |c| async move {
            if !c.hello().capabilities.contains(&skiff_host_api::Capability::disk_use()) {
                return Ok(skiff_host_api::HostDiskStores::default());
            }
            skiff_client::host::data::disk_stores(&c).await
        })
        .await
        .unwrap_or_default();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        return Ok(serde_json::json!({
            "shown": "cache",
            "cache_days": 0,
            "tree": {
                "name": "cache/", "path": "", "bytes": usage.bytes, "files": usage.images,
                "mtime": now, "dir": true, "frame": true,
                "state": { "kind": "prot", "why": "skiff-file", "label": "" },
                "children": [{
                    "name": "files/", "path": "files", "bytes": usage.image_bytes, "files": usage.images,
                    "mtime": now, "dir": true, "frame": false,
                    "state": { "kind": "prot", "why": "image", "label": "" }
                }]
            },
            "now": now, "daemon": true, "ledger_error": null, "unreadable": 0,
            "ledger": null, "stores": stores, "gone": []
        }));
    }
    let at = blocking(places).await?;
    let progress = std::sync::Arc::new(disk::Progress::default());
    let ticks = {
        let (progress, shown) = (progress.clone(), shown(&at.0));
        tauri::async_runtime::spawn(async move {
            loop {
                if on_progress.send(Counting { shown: shown.clone(), counted: progress.now() }).is_err() {
                    return;
                }
                tokio::time::sleep(TICK).await;
            }
        })
    };
    let s = sessions(&app).await;
    let stores = skiff_client::stores::disk_stores().await;
    let usage = blocking(move || Ok(count(s, at, stores, &progress))).await;
    ticks.abort();
    serde_json::to_value(usage?).map_err(|e| e.to_string())
}

/// Auto flush's age in days, in this computer's projects.toml. `0`: off.
#[tauri::command]
pub async fn set_cache_days(days: u32) -> Result<(), String> {
    let _own = crate::projects_watch::OwnEdit::quiet();
    blocking(move || config::set_skiff_agent(config::SkiffAgentKey::CacheDays(days))).await
}

/// The session log's age limit in days, in this computer's projects.toml.
/// `0`: all rows stay.
#[tauri::command]
pub async fn set_log_days(days: u32) -> Result<(), String> {
    let _own = crate::projects_watch::OwnEdit::quiet();
    blocking(move || config::set_log_days(days)).await
}

/// The session log's age limit on the selected Host: this computer's
/// projects.toml, or a remote Host's through `disk_use@1`. `0`: all rows stay.
#[tauri::command]
pub async fn set_host_log_days(app: Routed, days: u32) -> Result<(), String> {
    if app.remote() {
        return crate::connection::data_write(&app, |c| async move { skiff_client::host::data::session_log_days(&c, days).await }).await;
    }
    set_log_days(days).await
}

/// The ledger's auto prune age in days, in this computer's projects.toml.
/// `0`: the ledger keeps all.
#[tauri::command]
pub async fn set_ledger_days(days: u32) -> Result<(), String> {
    let _own = crate::projects_watch::OwnEdit::quiet();
    blocking(move || config::set_skiff_agent(config::SkiffAgentKey::LedgerDays(days))).await
}

/// What Prune does with `days`: the rows of the closed work it takes.
#[derive(Serialize)]
pub struct Pruned {
    rows: u64,
}

/// Prune's count: the rows of the work that closed at least `days` days ago,
/// by the rule `skiff ledger prune` uses, for every owner. Removes nothing.
#[tauri::command]
pub async fn prune_count(days: u32) -> Result<Pruned, String> {
    blocking(move || {
        let mut db = ledger::open_write(&ledger::path()?)?;
        Ok(Pruned { rows: ledger::prune_closed(&mut db, |_| true, i64::from(days) * 86_400, false)?.len() as u64 })
    })
    .await
}

/// Prune: removes those rows, by the same rule, read again in the
/// transaction that removes them. Returns the rows that went. The work
/// folders and result files stay, as with `skiff ledger prune --yes`.
#[tauri::command]
pub async fn prune_ledger(days: u32) -> Result<Pruned, String> {
    blocking(move || prune(i64::from(days) * 86_400)).await
}

/// One prune of the ledger at `secs`: the rows, then the journal by age, as
/// `skiff ledger prune --yes` does.
fn prune(secs: i64) -> anyhow::Result<Pruned> {
    let mut db = ledger::open_write(&ledger::path()?)?;
    let rows = ledger::prune_closed(&mut db, |_| true, secs, true)?.len() as u64;
    ledger::prune_journal(&db)?;
    Ok(Pruned { rows })
}

/// The ledger's auto prune runs at most once in this time.
const PRUNE_EVERY: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// When the ledger's auto prune last ran: a stamp file in this socket's state.
fn prune_stamp() -> std::path::PathBuf {
    skiff_core::state::events_path().with_file_name("ledger-prune.stamp")
}

/// Runs on its own thread from app start: once a day at most, the ledger
/// drops the work that closed more than `[skiff_agent] ledger_days` ago, by
/// the rule of Prune. Nothing with `0`, the default. One log line, no UI.
pub fn auto_prune() {
    loop {
        let days = config::load().map(|c| c.skiff_agent.ledger_days()).unwrap_or(0);
        let stamp = prune_stamp();
        let due = std::fs::metadata(&stamp).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_none_or(|age| age >= PRUNE_EVERY);
        let file = ledger::path().ok().filter(|f| f.is_file());
        if days > 0 && due {
            if let Some(_file) = file {
                match prune(i64::from(days) * 86_400) {
                    Ok(p) => eprintln!("ledger auto prune: removed {} rows of work closed more than {days} days ago", p.rows),
                    Err(e) => eprintln!("ledger auto prune: {e:#}"),
                }
                let _ = skiff_core::private_file::write(&stamp, "");
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(60 * 60));
    }
}

/// The size limit, in MB, of one file the cache copies on this computer.
#[tauri::command]
pub async fn cache_max_mb() -> Result<u32, String> {
    Ok(config::load().unwrap_or_default().skiff_agent.cache_max_mb())
}

/// Sets the size limit in this computer's projects.toml.
#[tauri::command]
pub async fn set_cache_max_mb(mb: u32) -> Result<(), String> {
    let _own = crate::projects_watch::OwnEdit::quiet();
    blocking(move || config::set_skiff_agent(config::SkiffAgentKey::CacheMaxMb(mb))).await
}

/// Flushes the items the dialog showed. The flush counts again and removes
/// only what is still stale and unchanged. Refused when the daemon does not
/// answer: the rule needs the session list.
#[tauri::command]
pub async fn flush_disk(handle: AppHandle, app: Routed, items: Vec<Expected>) -> Result<Flushed, String> {
    let Some(s) = sessions(&app).await else {
        return Err("Skiff cannot reach skiffd. A flush needs the session list.".into());
    };
    let out = blocking(move || {
        let (folder, cache, ledger, _) = places()?;
        Ok(disk::flush(&folder, &cache, &ledger, Some(&s), &skiff_core::state::socket(), &items))
    })
    .await;
    let _ = handle.emit(crate::drops::IMAGES_CHANGED, &app.route);
    out
}

/// The tree's path `rel` in the agent `folder`, with every link and `..`
/// resolved. Refused when it resolves outside the folder, also through a
/// link. Reads only: a missing folder stays missing.
fn inside(folder: &std::path::Path, rel: &str) -> anyhow::Result<std::path::PathBuf> {
    let rel = std::path::Path::new(rel);
    anyhow::ensure!(!rel.is_absolute(), "{} is not in the agent folder", rel.display());
    let root = std::fs::canonicalize(folder)?;
    let path = std::fs::canonicalize(root.join(rel))?;
    anyhow::ensure!(path.starts_with(&root), "{} is not in the agent folder", rel.display());
    Ok(path)
}

/// The agent folder's `rel`, as [`inside`] resolves it. Never makes the folder.
fn agent_path(rel: String) -> anyhow::Result<std::path::PathBuf> {
    inside(&skipper::folder(&config::load()?)?, &rel)
}

/// The passive document types a file row may send to the OS default app.
/// Any other file needs a Settings › Open with command. HTML, SVG and XML
/// can run scripts in a browser, so they are not on the list.
const PASSIVE: &[&str] = &[
    "md", "markdown", "txt", "text", "log", "json", "jsonl", "yaml", "yml", "toml", "csv", "tsv",
    "diff", "patch", "png", "jpg", "jpeg", "gif", "webp", "pdf",
];

/// The OS default app may take `file`: its extension is in [`PASSIVE`], and
/// it has no execute bit.
fn passive(file: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let exec = std::fs::metadata(file).map(|m| m.permissions().mode() & 0o111 != 0).unwrap_or(true);
    let ext = file.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    !exec && ext.is_some_and(|e| PASSIVE.contains(&e.as_str()))
}

/// A file row's click: opens the file as Settings › Open with says, with the
/// plan of [`crate::commands::open_file`]. Only a file inside the agent
/// folder. With no Open with command for it, only a [`passive`] file goes to
/// the default app. The plan is made once, after the check, and runs as made.
#[tauri::command]
pub async fn disk_open(path: String) -> Result<Opened, String> {
    use skiff_core::open::{plan_file, Plan};
    let (file, plan) = blocking(move || {
        let file = agent_path(path)?;
        anyhow::ensure!(file.is_file(), "{} is not a file", file.display());
        let open = config::client::load().map(|c| c.open).unwrap_or_default();
        let plan = plan_file(&file, &open);
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        anyhow::ensure!(!matches!(plan, Plan::Default) || passive(&file), "Skiff does not open {name} from Disk use. Set a command for it in Settings › Open with.");
        Ok((file, plan))
    })
    .await?;
    let cwd = file.parent().map(std::path::PathBuf::from).unwrap_or_else(|| "/".into());
    crate::commands::run_plan(plan, cwd, file).await
}

/// A folder row's Show in file manager: the folder shows selected in its
/// parent, by [`crate::commands::reveal`]. It never opens the folder, so a
/// bundle such as `x.app` does not start. Only a folder inside the agent folder.
#[tauri::command]
pub async fn disk_reveal(path: String) -> Result<(), String> {
    blocking(move || {
        let dir = agent_path(path)?;
        anyhow::ensure!(dir.is_dir(), "{} is not a folder", dir.display());
        crate::commands::reveal(&dir)
    })
    .await
}

/// Runs at app start on its own thread: removes what the rule finds stale
/// and older than `[skiff_agent] cache_days`. It asks skiffd for the
/// sessions and does nothing when skiffd does not answer. One log line, no UI.
pub fn auto_flush() {
    let Ok((folder, cache, ledger, days)) = places() else { return };
    if days == 0 {
        return;
    }
    let socket = skiff_core::state::socket();
    let sessions = tauri::async_runtime::block_on(async {
        let c = skiff_client::Client::connect(&socket).await.ok()?;
        c.list_sessions().await.ok()
    });
    let Some(s) = sessions else {
        eprintln!("auto flush: skiffd did not answer; nothing removed");
        return;
    };
    let out = disk::flush_old(&folder, &cache, &ledger, Some(&s), &socket, days);
    eprintln!("auto flush: removed {} files, {} from {}", out.files, skiff_client::agent_folder::size(out.bytes), folder.display());
}

#[cfg(test)]
mod tests {
    use super::{inside, passive};

    #[test]
    fn a_path_from_the_tree_stays_in_the_agent_folder() {
        let base = std::env::temp_dir().join(format!("skiff-disk-inside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let folder = base.join("skiff-agent");
        std::fs::create_dir_all(folder.join("results")).unwrap();
        std::fs::write(folder.join("results/a.md"), "a").unwrap();
        std::fs::write(base.join("secret"), "s").unwrap();
        std::os::unix::fs::symlink(base.join("secret"), folder.join("results/out")).unwrap();
        std::os::unix::fs::symlink(&base, folder.join("up")).unwrap();
        let root = std::fs::canonicalize(&folder).unwrap();

        assert_eq!(inside(&folder, "results/a.md").unwrap(), root.join("results/a.md"));
        assert_eq!(inside(&folder, "").unwrap(), root);
        assert_eq!(inside(&folder, "results/../results/a.md").unwrap(), root.join("results/a.md"));
        for out in ["../secret", "results/../../secret", "results/out", "up", "up/secret"] {
            assert!(inside(&folder, out).is_err(), "{out}");
        }
        let abs = base.join("secret");
        assert!(inside(&folder, abs.to_str().unwrap()).is_err());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn only_a_passive_file_goes_to_the_default_app() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("skiff-disk-passive-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        for (name, mode) in [("result.md", 0o644), ("Shot.PNG", 0o600), ("go.command", 0o644), ("Site.webloc", 0o644), ("tool", 0o755), ("notes.txt", 0o744), ("odd.xyz", 0o644), ("page.html", 0o644), ("pic.svg", 0o644)] {
            let f = base.join(name);
            std::fs::write(&f, "x").unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(mode)).unwrap();
        }
        for f in ["result.md", "Shot.PNG"] {
            assert!(passive(&base.join(f)), "{f}");
        }
        for f in ["go.command", "Site.webloc", "tool", "notes.txt", "odd.xyz", "page.html", "pic.svg"] {
            assert!(!passive(&base.join(f)), "{f}");
        }
        std::fs::remove_dir_all(&base).unwrap();
    }
}
