//! Settings › Disk use, as `appearance/diskUse.ts` and `appearance/diskTree.ts`
//! draw it: the stores Skiff keeps (work folders, ledger, session log, event
//! log), then the Skiff agent's folder as a tree with the rule's verdict on
//! each row. The rule and the flush are in `skiff_client::disk`.
use crate::i18n;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};

use anyhow::ensure;
use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Transformation, Window,
    base::{Button, TableCell, TableHead, TableRow},
    div,
    prelude::FluentBuilder,
    px, rgb, svg,
};
use skiff_client::{
    agent_folder::size,
    disk::{self, Expected, Flushed, Kind, Node, Progress, Usage, Verdict},
    ledger, skipper, stores,
};
use skiff_core::{
    config::{self, SkiffAgentKey},
    open::{Plan, open_default, plan_file},
    session::SessionInfo,
    state,
};
use skiff_host_api::{Capability, HostCacheUse, HostDiskStores, HostStore};

use super::{
    kit::{
        Btn,
        table::{body, table},
    },
    stops,
};
use crate::i18n::{fill, plural, tr};
use crate::{
    Workspace, icons,
    tree::rgba_of,
    ui::{Act, Confirm},
};

/// The keys of the page's pickers, and of the flush that the confirm dialog runs.
const K_CACHE: &str = "set.disk.cache";
const K_LEDGER: &str = "set.disk.ledger";
const K_LOG: &str = "set.disk.log";
const K_PRUNE_AGE: &str = "set.disk.prune.age";
const K_FLUSH: &str = "set.disk.flush";
/// The stop of the tree: its current row.
pub const ROWS: &str = "set.disk.rows";

/// The day choices of a Kept picker.
const DAYS: [u32; 7] = [7, 14, 30, 60, 90, 180, 365];
/// The day choices of the ledger's Prune.
const PRUNE_DAYS: [u32; 5] = [7, 14, 30, 60, 90];

/// The ledger's files in the agent folder's top level: the tree counts them in the folder's size.
const LEDGER_FILES: [&str; 3] = ["ledger.db", "ledger.db-wal", "ledger.db-shm"];

/// The grid of every table of the page, as `grid-template-columns` gives it:
/// `1.3fr 96px 120px 1fr 160px`. Each column: its share of the free room, and its fixed width.
const GRID: [(f32, f32); 5] = [(1.3, 0.), (0., 96.), (0., 120.), (1., 0.), (0., 160.)];

/// The passive document types a file row may send to the OS default app.
const PASSIVE: [&str; 20] = [
    "md", "markdown", "txt", "text", "log", "json", "jsonl", "yaml", "yml", "toml", "csv", "tsv",
    "diff", "patch", "png", "jpg", "jpeg", "gif", "webp", "pdf",
];

/// The mark of a row's state.
#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Use,
    Held,
    Prot,
    Stale,
    Mixed,
}

/// What a row of the tree shows, made one time after the count.
struct Info {
    /// The bytes a flush of the row removes.
    flush: u64,
    mark: Mark,
    text: String,
    label: String,
    /// Why a row with nothing to flush has no Flush.
    idle: String,
}

/// The ledger's row.
struct LedgerRow {
    bytes: u64,
    open: u64,
    closed: u64,
    days: u32,
    error: Option<String>,
}

/// A store that skiffd writes.
struct Store {
    bytes: u64,
    count: Option<u64>,
    reserve: u64,
    days: u32,
}

/// What a remote Host answers for the page: its file cache and the stores
/// its skiffd writes. No folder of this computer is counted for it.
struct HostUse {
    /// `None`: the Host does not offer its cache.
    cache: Option<HostCacheUse>,
    session_log: Option<Store>,
    event_log: Option<Store>,
}

fn host_store(x: HostStore) -> Store {
    Store {
        bytes: x.bytes,
        count: x.count,
        reserve: x.reserve,
        days: x.days,
    }
}

/// Every store's size on a remote Host, for the page's head and its tab.
fn host_total(u: &HostUse) -> u64 {
    u.cache.map_or(0, |c| c.bytes)
        + u.session_log.as_ref().map_or(0, |s| s.bytes)
        + u.event_log.as_ref().map_or(0, |e| e.bytes + e.reserve)
}

/// One count of the folder, with the stores beside it.
struct Loaded {
    usage: Usage,
    /// The folder with `~` for home.
    shown: String,
    cache_days: u32,
    ledger: Option<LedgerRow>,
    session_log: Option<Store>,
    event_log: Option<Store>,
    /// The tree's paths of Skipper folders whose project or fleet is gone.
    gone: Vec<String>,
    info: HashMap<String, Info>,
    /// The work folders, and those with something to flush.
    folders: u64,
    can: u64,
}

/// The Folder row: the folder projects.toml names, and why it is not usable.
struct FolderRow {
    configured: String,
    why: Option<String>,
}

/// A count that runs: its totals, and the folder with `~` for home when it is known.
#[derive(Default)]
struct Run {
    progress: Progress,
    shown: OnceLock<String>,
}

/// What the page keeps while Settings is open.
#[derive(Default)]
pub struct State {
    /// The shown remote Host's answer. This computer's count is `loaded`.
    host: Option<HostUse>,
    loaded: Option<Loaded>,
    folder: Option<FolderRow>,
    /// The count that runs.
    counting: Option<Arc<Run>>,
    progress_timer: Option<gpui::Task<()>>,
    /// "Removing N files (X)…" while a flush runs.
    flushing: Option<String>,
    /// "Removed N files, X." after a flush.
    removed: Option<String>,
    error: Option<String>,
    /// The open folders, by path.
    open: Option<HashSet<String>>,
    /// The current row's path.
    cur: String,
    /// The ledger's Prune confirm: the age, and the rows it takes (`None` while it counts).
    confirm: Option<(u32, Option<u64>)>,
}

impl State {
    /// A count or a flush runs: the page shows the last numbers, and Flush waits.
    fn busy(&self) -> bool {
        self.counting.is_some() || self.flushing.is_some()
    }
}

/// A number as English writes it: "1,204".
fn num(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A plural line: "1 file", "1,204 files".
fn many(n: u64, key: &str) -> String {
    fill(plural(key, n), &[("count", &num(n))])
}

fn files(n: u64) -> String {
    many(n, "disk.files")
}

fn days(n: u32) -> String {
    many(u64::from(n), "disk.days")
}

fn rows_words(n: u64) -> String {
    many(n, "disk.rows")
}

/// The words of a Kept picker's value.
fn kept_words(d: u32) -> String {
    if d == 0 {
        tr("disk.keepAll").to_owned()
    } else {
        days(d)
    }
}

/// The entries of a Kept picker: Keep all, then the ages. A value set elsewhere shows too.
fn day_options(value: u32, choices: &[u32], keep_all: bool) -> Vec<(String, String)> {
    let mut list: Vec<u32> = choices.to_vec();
    if value > 0 && !list.contains(&value) {
        list.push(value);
    }
    list.sort_unstable();
    let mut out = Vec::new();
    if keep_all {
        out.push(("0".to_owned(), tr("disk.keepAll").to_owned()));
    }
    out.extend(list.into_iter().map(|d| (d.to_string(), days(d))));
    out
}

/// "4 min ago", "3 h ago", "2 days ago" from `now`.
fn ago(t: i64, now: i64) -> String {
    let round = |x: f64| (x + 0.5).floor() as i64;
    let m = round((now - t) as f64 / 60.).max(1);
    if m < 60 {
        many(m as u64, "disk.agoMin")
    } else if m < 48 * 60 {
        many(round(m as f64 / 60.) as u64, "disk.agoHours")
    } else {
        many(round(m as f64 / 1440.) as u64, "disk.agoDays")
    }
}

fn word(k: Kind) -> &'static str {
    match k {
        Kind::Use => tr("disk.kind.use"),
        Kind::Held => tr("disk.kind.held"),
        Kind::Prot => tr("disk.kind.prot"),
        Kind::Stale => tr("disk.kind.stale"),
    }
}

fn mark_of(k: Kind) -> Mark {
    match k {
        Kind::Use => Mark::Use,
        Kind::Held => Mark::Held,
        Kind::Prot => Mark::Prot,
        Kind::Stale => Mark::Stale,
    }
}

/// The reason code of a verdict, in words.
fn why(code: &str) -> &str {
    match code {
        "done" => tr("disk.why.done"),
        "no-folder" => tr("disk.why.noFolder"),
        "image" => tr("disk.why.image"),
        "clean-checkout" => tr("disk.why.cleanCheckout"),
        "working" => tr("disk.why.working"),
        "open" => tr("disk.why.open"),
        "plan-open" => tr("disk.why.planOpen"),
        "pane-working" => tr("disk.why.paneWorking"),
        "pane" => tr("disk.why.pane"),
        "skiff-file" => tr("disk.why.skiffFile"),
        "pinned" => tr("disk.why.pinned"),
        "unreadable" => tr("disk.why.unreadable"),
        "dirty" => tr("disk.why.dirty"),
        "ahead" => tr("disk.why.ahead"),
        "no-upstream" => tr("disk.why.noUpstream"),
        "checkout" => tr("disk.why.checkout"),
        "no-daemon" => tr("disk.why.noDaemon"),
        "no-ledger" => tr("disk.why.noLedger"),
        other => other,
    }
}

/// "Stale · done", "In use · changed 4 min ago".
fn verdict_text(v: &Verdict, now: i64) -> String {
    let reason = match v.changed {
        Some(at) if v.why == "changed" => fill(tr("disk.changedAgo"), &[("ago", &ago(at, now))]),
        _ => why(v.why).to_owned(),
    };
    format!("{} · {reason}", word(v.kind))
}

/// A reason group in the flush dialog.
fn group_name(v: &Verdict) -> String {
    if v.why == "changed" {
        return if v.kind == Kind::Use {
            tr("disk.group.useChanged").to_owned()
        } else {
            tr("disk.group.heldChanged").to_owned()
        };
    }
    format!("{} · {}", word(v.kind), why(v.why))
}

fn stale(n: &Node) -> bool {
    n.state.as_ref().is_some_and(|v| v.kind == Kind::Stale)
}

/// Every file under `n` is stale, and `n` is not one of Skiff's folders.
fn all_stale(n: &Node) -> bool {
    if n.frame {
        return false;
    }
    if n.children.is_empty() {
        stale(n)
    } else {
        n.children.iter().all(all_stale)
    }
}

/// What a flush of `n` removes: each largest part whose files are all stale. The rest stays.
fn plan<'a>(n: &'a Node, go: &mut Vec<&'a Node>, keep: &mut Vec<&'a Node>) {
    if !n.path.is_empty() && all_stale(n) {
        go.push(n);
    } else if !n.children.is_empty() {
        for c in &n.children {
            plan(c, go, keep);
        }
    } else if !stale(n) {
        keep.push(n);
    }
}

/// The files of `n`: its leaves. A folded folder and an empty folder each count as one.
fn leaves<'a>(n: &'a Node, out: &mut Vec<&'a Node>) {
    if n.children.is_empty() {
        out.push(n);
    } else {
        for c in &n.children {
            leaves(c, out);
        }
    }
}

/// The node at `path`.
fn find<'a>(n: &'a Node, path: &str) -> Option<&'a Node> {
    if n.path == path {
        return Some(n);
    }
    n.children
        .iter()
        .find(|c| {
            path == c.path
                || path
                    .strip_prefix(c.path.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
        })
        .and_then(|c| find(c, path))
}

/// The path of the folder that holds `path`.
fn parent_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// The rows to draw: an open folder shows its children.
fn visible<'a>(
    n: &'a Node,
    depth: usize,
    open: &HashSet<String>,
    out: &mut Vec<(&'a Node, usize)>,
) {
    out.push((n, depth));
    if open.contains(&n.path) {
        for c in &n.children {
            visible(c, depth + 1, open, out);
        }
    }
}

/// The lines of one REMOVE or KEEP section of the flush dialog: its sum,
/// then one line for each reason with its files, bytes and up to three names.
fn section(title: &str, nodes: &[&Node], scope: &Node, out: &mut Vec<String>) {
    struct Group {
        name: String,
        files: u64,
        bytes: u64,
        names: Vec<String>,
    }
    let mut groups: Vec<Group> = Vec::new();
    for n in nodes {
        let mut ls = Vec::new();
        leaves(n, &mut ls);
        for l in ls {
            let Some(v) = &l.state else { continue };
            let key = group_name(v);
            let at = match groups.iter().position(|g| g.name == key) {
                Some(at) => at,
                None => {
                    groups.push(Group {
                        name: key,
                        files: 0,
                        bytes: 0,
                        names: Vec::new(),
                    });
                    groups.len() - 1
                }
            };
            let g = &mut groups[at];
            g.files += l.files;
            g.bytes += l.bytes;
            // The name a line shows: the work folder or the top part under the scope.
            let rel = l
                .path
                .strip_prefix(scope.path.as_str())
                .unwrap_or(&l.path)
                .trim_start_matches('/');
            let first = rel.split('/').next().unwrap_or_default();
            let shown = if first.is_empty() {
                l.name.trim_end_matches('/').to_owned()
            } else {
                first.to_owned()
            };
            if !g.names.contains(&shown) {
                g.names.push(shown);
            }
        }
    }
    if groups.is_empty() {
        return;
    }
    groups.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    let all_files: u64 = groups.iter().map(|g| g.files).sum();
    let all_bytes: u64 = groups.iter().map(|g| g.bytes).sum();
    out.push(format!(
        "{title} · {} · {}",
        files(all_files),
        size(all_bytes)
    ));
    for g in groups {
        let mut names = g
            .names
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join(" · ");
        if g.names.len() > 3 {
            names.push_str(&format!(" · {}", i18n::arg("disk.more", "count", g.names.len() - 3)));
        }
        out.push(format!(
            "{} · {} · {} · {names}",
            g.name,
            size(g.bytes),
            files(g.files)
        ));
    }
}

/// The sums of the leaves under a node, for its row.
#[derive(Default)]
struct Agg {
    flush: u64,
    /// The leaves with a verdict, their files, and the files that stay.
    leaves: u64,
    files: u64,
    stay: u64,
    /// The first leaf's words, label and kind. `one_*`: every leaf has the same.
    text: String,
    label: String,
    kind: Option<Kind>,
    one_text: bool,
    one_label: bool,
    one_kind: bool,
    has_use: bool,
    has_held: bool,
    /// The newest change that holds a leaf.
    changed: i64,
}

/// Makes each node's row words, and sorts each folder's children by CAN FLUSH, then by name.
fn weigh(n: &mut Node, now: i64, out: &mut HashMap<String, Info>) -> Agg {
    let mut a = Agg::default();
    if n.children.is_empty() {
        if let Some(v) = &n.state {
            let is_stale = v.kind == Kind::Stale;
            a = Agg {
                flush: if is_stale { n.bytes } else { 0 },
                leaves: 1,
                files: n.files,
                stay: if is_stale { 0 } else { n.files },
                text: verdict_text(v, now),
                label: v.label.clone(),
                kind: Some(v.kind),
                one_text: true,
                one_label: true,
                one_kind: true,
                has_use: v.kind == Kind::Use,
                has_held: v.kind == Kind::Held,
                changed: if v.why == "changed" {
                    v.changed.unwrap_or(0)
                } else {
                    0
                },
            };
        }
    } else {
        for c in n.children.iter_mut() {
            let b = weigh(c, now, out);
            a.flush += b.flush;
            a.changed = a.changed.max(b.changed);
            if b.leaves == 0 {
                continue;
            }
            if a.leaves == 0 {
                a.one_text = b.one_text;
                a.one_label = b.one_label;
                a.one_kind = b.one_kind;
                a.kind = b.kind;
                a.text = b.text;
                a.label = b.label;
            } else {
                a.one_text = a.one_text && b.one_text && b.text == a.text;
                a.one_label = a.one_label && b.one_label && b.label == a.label;
                a.one_kind = a.one_kind && b.one_kind && b.kind == a.kind;
            }
            a.leaves += b.leaves;
            a.files += b.files;
            a.stay += b.stay;
            a.has_use = a.has_use || b.has_use;
            a.has_held = a.has_held || b.has_held;
        }
        let seen: &HashMap<String, Info> = out;
        let flush_of = |x: &Node| seen.get(&x.path).map_or(0, |i| i.flush);
        n.children.sort_by(|x, y| {
            flush_of(y)
                .cmp(&flush_of(x))
                .then_with(|| x.name.to_lowercase().cmp(&y.name.to_lowercase()))
        });
    }
    let title = n.work.as_ref().map(|w| w.title.clone()).unwrap_or_default();
    // A row's STATE cell: one verdict, or Mixed with the count of files that stay.
    let (mark, text, label) = match a.kind {
        None => (Mark::Stale, tr("disk.empty").to_owned(), title),
        Some(k) if a.one_text => {
            let label = if !title.is_empty() {
                title
            } else if a.one_label {
                a.label.clone()
            } else {
                String::new()
            };
            (mark_of(k), a.text.clone(), label)
        }
        _ if a.stay == 0 => (Mark::Stale, tr("disk.kind.stale").to_owned(), title),
        Some(k) if a.stay == a.files => {
            let k = if a.one_kind {
                k
            } else if a.has_use {
                Kind::Use
            } else if a.has_held {
                Kind::Held
            } else {
                Kind::Prot
            };
            (mark_of(k), word(k).to_owned(), title)
        }
        _ => (Mark::Mixed, many(a.stay, "disk.mixed"), title),
    };
    let idle = if a.changed > 0 {
        fill(tr("disk.changedAgoCap"), &[("ago", &ago(a.changed, now))])
    } else {
        tr("disk.nothingToFlush").to_owned()
    };
    out.insert(
        n.path.clone(),
        Info {
            flush: a.flush,
            mark,
            text,
            label,
            idle,
        },
    );
    a
}

/// Each work folder: a folder right under a `results` folder.
fn work_folders<'a>(n: &'a Node, in_results: bool, out: &mut Vec<&'a Node>) {
    for c in n.children.iter().filter(|c| c.dir) {
        if in_results {
            out.push(c);
        } else {
            work_folders(c, c.name.trim_end_matches('/') == "results", out);
        }
    }
}

/// The folder with `~` for home.
fn tilde(folder: &Path) -> String {
    let home = skipper::home().ok();
    match home.as_deref().and_then(|h| folder.strip_prefix(h).ok()) {
        Some(rel) if rel.as_os_str().is_empty() => "~".to_owned(),
        Some(rel) => format!("~/{}", rel.display()),
        None => folder.display().to_string(),
    }
}

/// The ledger's row. `None` without a ledger file.
fn ledger_row(file: &Path, days: u32) -> Option<LedgerRow> {
    if !file.is_file() {
        return None;
    }
    let bytes = stores::size_on_disk(file);
    Some(match ledger::work_counts(file) {
        Ok((open, closed)) => LedgerRow {
            bytes,
            open,
            closed,
            days,
            error: None,
        },
        Err(e) => LedgerRow {
            bytes,
            open: 0,
            closed: 0,
            days,
            error: Some(format!("{e:#}")),
        },
    })
}

/// Counts the folder and reads the ledger row.
fn load(
    sessions: Option<Vec<SessionInfo>>,
    session_log: Option<Store>,
    event_log: Option<Store>,
    run: &Run,
) -> anyhow::Result<Loaded> {
    let cfg = config::load()?;
    let folder = skipper::make_folder(&cfg)?;
    let cache = skipper::cache_dir(&cfg)?;
    let ledger_file = ledger::path()?;
    let _ = run.shown.set(tilde(&folder));
    let mut usage = disk::usage(
        &folder,
        &cache,
        &ledger_file,
        sessions.as_deref(),
        &state::socket(),
        &run.progress,
    );
    let shown = tilde(&usage.folder);
    // The agent folder's row has the folder's name.
    usage.tree.name = format!("{}/", shown.rsplit('/').next().unwrap_or(&shown));
    let mut info = HashMap::new();
    let now = usage.now;
    weigh(&mut usage.tree, now, &mut info);
    let mut work = Vec::new();
    work_folders(&usage.tree, false, &mut work);
    let can = work
        .iter()
        .filter(|f| info.get(&f.path).is_some_and(|i| i.flush > 0))
        .count() as u64;
    let folders = work.len() as u64;
    Ok(Loaded {
        shown,
        cache_days: cfg.skiff_agent.cache_days(),
        ledger: ledger_row(&ledger_file, cfg.skiff_agent.ledger_days()),
        session_log,
        event_log,
        gone: skipper::gone_folders(&cfg),
        info,
        folders,
        can,
        usage,
    })
}

/// The Folder row, from `[skiff_agent]` and the folder's state.
fn folder_row() -> Option<FolderRow> {
    let cfg = config::load().ok()?;
    let set = skipper::settings(&cfg).ok()?;
    let why = match set.folder_status.as_str() {
        "other" => Some(tr("skipper.folderOther").to_owned()),
        "refused" | "missing" => Some(
            set.folder_error
                .clone()
                .unwrap_or_else(|| tr("skipper.refused").to_owned()),
        ),
        _ => None,
    };
    Some(FolderRow {
        configured: set.configured,
        why,
    })
}

/// The tree's path `rel` in the agent folder, with every link and `..`
/// resolved. Refused when it resolves outside the folder. Reads only.
fn agent_path(rel: &str) -> anyhow::Result<PathBuf> {
    let folder = skipper::folder(&config::load()?)?;
    let rel = Path::new(rel);
    ensure!(
        !rel.is_absolute(),
        i18n::arg("gpui.outsideAgent", "path", &rel.display())
    );
    let root = std::fs::canonicalize(folder)?;
    let path = std::fs::canonicalize(root.join(rel))?;
    ensure!(
        path.starts_with(&root),
        i18n::arg("gpui.outsideAgent", "path", &rel.display())
    );
    Ok(path)
}

/// The OS default app may take `file`: its type is passive, and it has no execute bit.
fn passive(file: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let exec = std::fs::metadata(file)
        .map(|m| m.permissions().mode() & 0o111 != 0)
        .unwrap_or(true);
    let ext = file
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    !exec && ext.is_some_and(|e| PASSIVE.contains(&e.as_str()))
}

/// One prune of the ledger at `secs`: the rows, then the journal by age.
fn prune(secs: i64, yes: bool) -> anyhow::Result<u64> {
    let mut db = ledger::open_write(&ledger::path()?)?;
    let rows = ledger::prune_closed(&mut db, |_| true, secs, yes)?.len() as u64;
    if yes {
        ledger::prune_journal(&db)?;
    }
    Ok(rows)
}

/// The work folders' size: the agent folder without the ledger, which has its own row.
fn work_bytes(u: &Loaded) -> u64 {
    let ledger: u64 = u
        .usage
        .tree
        .children
        .iter()
        .filter(|c| !c.dir && LEDGER_FILES.contains(&c.name.as_str()))
        .map(|c| c.bytes)
        .sum();
    u.usage.tree.bytes.saturating_sub(ledger)
}

/// Every store's size, for the page's head and its tab.
fn stores_total(u: &Loaded) -> u64 {
    work_bytes(u)
        + u.ledger.as_ref().map_or(0, |l| l.bytes)
        + u.session_log.as_ref().map_or(0, |s| s.bytes)
        + u.event_log.as_ref().map_or(0, |e| e.bytes + e.reserve)
}

/// What the count does now: "Counting ~/skiff-agent…" or "Checking git worktrees: 12 of 36".
fn phase(run: &Run) -> String {
    let Some(shown) = run.shown.get() else {
        return tr("disk.countingStart").to_owned();
    };
    let p = run.progress.now();
    if p.walked && p.repos > p.checked {
        fill(
            tr("disk.checking"),
            &[("done", &num(p.checked)), ("all", &num(p.repos))],
        )
    } else {
        fill(tr("disk.counting"), &[("folder", shown)])
    }
}

/// The head while it counts: the phase, then the files and bytes walked.
fn counting_line(run: &Run) -> String {
    if run.shown.get().is_none() {
        return phase(run);
    }
    let p = run.progress.now();
    let checking = p.walked && p.repos > p.checked;
    format!(
        "{}{}{} · {}",
        phase(run),
        if checking { " · " } else { " " },
        files(p.files),
        size(p.bytes)
    )
}

/// The status line after a flush.
fn flushed_line(out: &Flushed) -> String {
    let mut lines = vec![fill(
        tr("disk.removed"),
        &[("files", &files(out.files)), ("size", &size(out.bytes))],
    )];
    if out.kept > 0 {
        lines.push(fill(
            tr("disk.kept"),
            &[("items", &many(out.kept, "disk.items"))],
        ));
    }
    if out.rows > 0 {
        lines.push(many(out.rows, "disk.rowsFlushed"));
    }
    lines.join(tr("sentence.join"))
}

impl Workspace {
    fn disk_state(&self) -> Option<&State> {
        self.settings.as_ref().map(|s| &s.disk)
    }

    fn disk_state_mut(&mut self) -> Option<&mut State> {
        self.settings.as_mut().map(|s| &mut s.disk)
    }

    /// The page counts the folder. The tab's count comes from it.
    pub fn open_disk(&mut self, _shown: bool, cx: &mut Context<Self>) {
        self.disk_count(false, cx);
    }

    /// Counts the folder. Until the answer comes, the page says what the count
    /// does. A count that runs is not started again. `keep_error`: the error
    /// line of the flush before it stays.
    fn disk_count(&mut self, keep_error: bool, cx: &mut Context<Self>) {
        if self.remote() {
            return self.disk_count_host(cx);
        }
        let Some(settings) = self.settings.as_mut() else {
            return;
        };
        let s = &mut settings.disk;
        // The tab uses the final total. Only the open page shows progress.
        if settings.tab == super::Tab::Disk {
            s.progress_timer = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(150)).await;
                    let visible = this.update(cx, |view, cx| {
                        let visible = view.settings.as_ref().is_some_and(|s| {
                            s.tab == super::Tab::Disk && s.disk.counting.is_some()
                        }) && !view.tab_away(super::Tab::Disk);
                        if visible {
                            cx.notify();
                        }
                        visible
                    });
                    if !matches!(visible, Ok(true)) {
                        break;
                    }
                }
            }));
        }
        if s.counting.is_some() {
            return;
        }
        let run = Arc::new(Run::default());
        let current = run.clone();
        s.counting = Some(run.clone());
        self.bg_client(
            cx,
            move |client| async move {
                let sessions = client.list_sessions().await.ok();
                let st = stores::disk_stores().await;
                let session_log = st.session_log.map(|x| Store {
                    bytes: x.bytes,
                    count: x.count,
                    reserve: x.reserve,
                    days: x.days,
                });
                let event_log = st.event_log.map(|x| Store {
                    bytes: x.bytes,
                    count: x.count,
                    reserve: x.reserve,
                    days: x.days,
                });
                let loaded =
                    load(sessions, session_log, event_log, &run).map_err(|e| format!("{e:#}"));
                (loaded, folder_row())
            },
            move |this, (loaded, folder): (Result<Loaded, String>, Option<FolderRow>), _| {
                let Some(s) = this.disk_state_mut() else {
                    return;
                };
                // Settings may have closed and started a new count.
                if !s.counting.as_ref().is_some_and(|r| Arc::ptr_eq(r, &current)) {
                    return;
                }
                s.progress_timer = None;
                s.counting = None;
                s.folder = folder;
                match loaded {
                    Ok(l) => {
                        s.loaded = Some(l);
                        if !keep_error {
                            s.error = None;
                        }
                    }
                    Err(e) => s.error = Some(e),
                }
                let Some(u) = &s.loaded else { return };
                let tree = &u.usage.tree;
                if find(tree, &s.cur).is_none() {
                    s.cur.clear();
                }
                // The agent folder and its `results` and `projects` open first.
                if s.open.is_none() {
                    let mut open: HashSet<String> = tree
                        .children
                        .iter()
                        .filter(|c| c.path == "results" || c.path == "projects")
                        .map(|c| c.path.clone())
                        .collect();
                    open.insert(String::new());
                    s.open = Some(open);
                }
            },
        );
    }

    /// A remote Host's page: its cache and its stores, as the Host answers.
    fn disk_count_host(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.host_data() else {
            return;
        };
        let has_cache = c.hello().require(&Capability::image_cache()).is_ok();
        // A Host from before `disk_use` has no stores to show.
        let has_logs = c.hello().require(&Capability::disk_use()).is_ok();
        if !has_cache && !has_logs {
            if let Some(s) = self.disk_state_mut() {
                s.host = None;
                s.error = Some(Self::host_refusal("hostCaps.disk_use"));
            }
            return;
        }
        self.bg_host(
            cx,
            c,
            move |c| async move {
                use skiff_client::host::data;
                let cache = if has_cache {
                    Some(data::cache_use(&c).await.map_err(data::message))
                } else {
                    None
                };
                let logs = if has_logs {
                    data::disk_stores(&c).await.unwrap_or_default()
                } else {
                    HostDiskStores::default()
                };
                (cache, logs)
            },
            |this, (cache, logs): (Option<Result<HostCacheUse, String>>, HostDiskStores), _| {
                let Some(s) = this.disk_state_mut() else {
                    return;
                };
                let (cache, error) = match cache {
                    Some(Ok(u)) => (Some(u), None),
                    Some(Err(e)) => (None, Some(e)),
                    None => (None, None),
                };
                s.error = error;
                s.host = Some(HostUse {
                    cache,
                    session_log: logs.session_log.map(host_store),
                    event_log: logs.event_log.map(host_store),
                });
            },
        );
    }

    /// The page has no text field.
    pub fn commit_disk(&mut self, _key: &str, _text: &str, _cx: &mut Context<Self>) {}

    /// A pick in a Kept picker or in the Prune's age picker, or the Remove of the flush dialog.
    pub fn pick_disk(&mut self, key: &str, value: &str, cx: &mut Context<Self>) {
        // A remote Host's page sets one thing: the session log's age, on the Host.
        if self.remote() {
            if key == K_LOG
                && let Ok(d) = value.parse::<u32>()
                && let Some(c) = self.host_can(Capability::disk_use())
            {
                self.bg_host(
                    cx,
                    c,
                    move |c| async move {
                        skiff_client::host::data::session_log_days(&c, d)
                            .await
                            .map_err(skiff_client::host::data::message)
                    },
                    move |this, out: Result<(), String>, _| {
                        let Some(s) = this.disk_state_mut() else {
                            return;
                        };
                        match out {
                            Ok(()) => {
                                s.error = None;
                                if let Some(l) = s.host.as_mut().and_then(|u| u.session_log.as_mut())
                                {
                                    l.days = d;
                                }
                            }
                            Err(e) => s.error = Some(e),
                        }
                    },
                );
            }
            return;
        }
        match key {
            K_FLUSH => self.disk_flush(value, cx),
            K_PRUNE_AGE => {
                if let Ok(d) = value.parse::<u32>() {
                    self.disk_prune_open(d, cx);
                }
            }
            K_CACHE | K_LEDGER | K_LOG => {
                if let Ok(d) = value.parse::<u32>() {
                    self.disk_set_days(key, d, cx);
                }
            }
            _ => {}
        }
    }

    /// Saves an age in projects.toml: `[skiff_agent] cache_days` or `ledger_days`, or `[sessions] log_days`.
    fn disk_set_days(&mut self, key: &str, d: u32, cx: &mut Context<Self>) {
        // This computer's folder and config: not a remote Host's.
        if self.remote() {
            return;
        }
        let which = key.to_owned();
        self.bg(
            cx,
            move || {
                let out = match which.as_str() {
                    K_CACHE => config::set_skiff_agent(SkiffAgentKey::CacheDays(d)),
                    K_LEDGER => config::set_skiff_agent(SkiffAgentKey::LedgerDays(d)),
                    _ => config::set_log_days(d),
                };
                (which, out.map_err(|e| format!("{e:#}")))
            },
            move |this, (which, out): (String, Result<(), String>), _| {
                let Some(s) = this.disk_state_mut() else {
                    return;
                };
                if let Err(e) = out {
                    s.error = Some(e);
                    return;
                }
                s.error = None;
                let Some(u) = &mut s.loaded else { return };
                match which.as_str() {
                    K_CACHE => u.cache_days = d,
                    K_LEDGER => {
                        if let Some(l) = &mut u.ledger {
                            l.days = d;
                        }
                    }
                    _ => {
                        if let Some(l) = &mut u.session_log {
                            l.days = d;
                        }
                    }
                }
            },
        );
    }

    /// Flush on a row: the dialog says what goes and what stays, by reason.
    fn disk_ask_flush(&mut self, path: &str) {
        let Some(s) = self.disk_state_mut() else {
            return;
        };
        if s.busy() {
            return;
        }
        s.cur = path.to_owned();
        let Some(u) = &s.loaded else { return };
        let Some(n) = find(&u.usage.tree, path) else {
            return;
        };
        let (mut go, mut keep) = (Vec::new(), Vec::new());
        plan(n, &mut go, &mut keep);
        let all_files: u64 = go.iter().map(|x| x.files).sum();
        let all_bytes: u64 = go.iter().map(|x| x.bytes).sum();
        let scope = if n.path.is_empty() {
            format!("{}/", u.shown)
        } else {
            format!("{}/{}/", u.shown, n.path)
        };
        let mut lines = vec![fill(tr("disk.in"), &[("folder", &scope)])];
        section(tr("disk.sectionRemove"), &go, n, &mut lines);
        section(tr("disk.sectionKeep"), &keep, n, &mut lines);
        let confirm = Confirm {
            title: fill(
                tr("disk.removeTitle"),
                &[("files", &files(all_files)), ("size", &size(all_bytes))],
            ),
            body: lines.join("\n"),
            action: tr("disk.remove").to_owned(),
            act: Act::Pick(K_FLUSH.to_owned(), path.to_owned()),
        };
        self.confirm = Some(confirm);
    }

    /// Runs the flush of the row at `path`. While it runs, the status line says
    /// what it removes and every Flush waits. Then the line says what went, and
    /// the page counts again. The flush itself counts again and removes only
    /// what is still stale and unchanged.
    fn disk_flush(&mut self, path: &str, cx: &mut Context<Self>) {
        // This computer's folder and config: not a remote Host's.
        if self.remote() {
            return;
        }
        let Some(s) = self.disk_state_mut() else {
            return;
        };
        if s.busy() {
            return;
        }
        let Some(u) = &s.loaded else { return };
        let Some(n) = find(&u.usage.tree, path) else {
            return;
        };
        let (mut go, mut keep) = (Vec::new(), Vec::new());
        plan(n, &mut go, &mut keep);
        let items: Vec<Expected> = go
            .iter()
            .map(|x| Expected {
                path: x.path.clone(),
                bytes: x.bytes,
                files: x.files,
                mtime: x.mtime,
            })
            .collect();
        let all_files: u64 = go.iter().map(|x| x.files).sum();
        let all_bytes: u64 = go.iter().map(|x| x.bytes).sum();
        s.flushing = Some(fill(
            tr("disk.removing"),
            &[("files", &files(all_files)), ("size", &size(all_bytes))],
        ));
        s.removed = None;
        s.error = None;
        self.bg_client(
            cx,
            move |client| async move {
                // The rule needs the session list.
                let Ok(sessions) = client.list_sessions().await else {
                    return Err(tr("disk.noDaemon").to_owned());
                };
                let run = || -> anyhow::Result<Flushed> {
                    let cfg = config::load()?;
                    let folder = skipper::make_folder(&cfg)?;
                    let cache = skipper::cache_dir(&cfg)?;
                    let ledger_file = ledger::path()?;
                    Ok(disk::flush(
                        &folder,
                        &cache,
                        &ledger_file,
                        Some(sessions.as_slice()),
                        &state::socket(),
                        &items,
                    ))
                };
                run().map_err(|e| format!("{e:#}"))
            },
            |this, out: Result<Flushed, String>, cx| {
                if let Some(s) = this.disk_state_mut() {
                    s.flushing = None;
                    match out {
                        Ok(f) => {
                            s.removed = Some(flushed_line(&f));
                            s.error = (!f.errors.is_empty()).then(|| f.errors.join("\n"));
                        }
                        Err(e) => s.error = Some(e),
                    }
                }
                this.disk_count(true, cx);
            },
        );
    }

    /// Opens the ledger's Prune under its row at `d` days, and counts what it takes.
    fn disk_prune_open(&mut self, d: u32, cx: &mut Context<Self>) {
        // This computer's folder and config: not a remote Host's.
        if self.remote() {
            return;
        }
        let Some(s) = self.disk_state_mut() else {
            return;
        };
        s.confirm = Some((d, None));
        self.bg(
            cx,
            move || prune(i64::from(d) * 86_400, false).map_err(|e| format!("{e:#}")),
            move |this, out: Result<u64, String>, _| {
                let Some(s) = this.disk_state_mut() else {
                    return;
                };
                match out {
                    Ok(rows) => {
                        if let Some((days, n)) = &mut s.confirm
                            && *days == d
                        {
                            *n = Some(rows);
                        }
                    }
                    Err(e) => {
                        s.error = Some(e);
                        s.confirm = None;
                    }
                }
            },
        );
    }

    /// Prune: the rows of the closed work at the age go. The line says how many went.
    fn disk_prune_run(&mut self, cx: &mut Context<Self>) {
        // This computer's folder and config: not a remote Host's.
        if self.remote() {
            return;
        }
        let Some(s) = self.disk_state_mut() else {
            return;
        };
        let Some((d, _)) = s.confirm.take() else {
            return;
        };
        s.flushing = Some(tr("disk.pruning").to_owned());
        s.removed = None;
        s.error = None;
        self.bg(
            cx,
            move || prune(i64::from(d) * 86_400, true).map_err(|e| format!("{e:#}")),
            |this, out: Result<u64, String>, cx| {
                if let Some(s) = this.disk_state_mut() {
                    s.flushing = None;
                    match out {
                        Ok(rows) => {
                            s.removed = Some(many(rows, "disk.pruned"));
                        }
                        Err(e) => s.error = Some(e),
                    }
                }
                this.disk_count(true, cx);
            },
        );
    }

    /// Opens or closes the folder at `path`. It becomes the current row.
    fn disk_toggle(&mut self, path: &str) {
        let Some(s) = self.disk_state_mut() else {
            return;
        };
        let folds = s
            .loaded
            .as_ref()
            .and_then(|u| find(&u.usage.tree, path))
            .is_some_and(|n| !n.children.is_empty());
        if !folds {
            return;
        }
        let open = s.open.get_or_insert_with(HashSet::new);
        if !open.remove(path) {
            open.insert(path.to_owned());
        }
        s.cur = path.to_owned();
    }

    /// A file row's click: the file opens in the OS default app when Settings ›
    /// Open with has no command for it and its type is passive. Only a file
    /// inside the agent folder. It changes nothing.
    fn disk_open_file(&mut self, path: &str, cx: &mut Context<Self>) {
        // This computer's folder and config: not a remote Host's.
        if self.remote() {
            return;
        }
        let rel = path.to_owned();
        self.bg(
            cx,
            move || {
                let run = || -> anyhow::Result<()> {
                    let file = agent_path(&rel)?;
                    ensure!(file.is_file(), i18n::arg("gpui.notFile", "path", &file.display()));
                    let open = config::client::load().map(|c| c.open).unwrap_or_default();
                    let plan = plan_file(&file, &open);
                    let name = file
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    ensure!(
                        !matches!(plan, Plan::Default) || passive(&file),
                        i18n::arg("gpui.diskOpen", "name", &name)
                    );
                    match plan {
                        Plan::Default => open_default(&file),
                        // An Open with command runs in the peek, which this client does not have.
                        Plan::Run(_) => Ok(()),
                    }
                };
                run().map_err(|e| format!("{e:#}"))
            },
            |this, out: Result<(), String>, _| {
                if let (Err(e), Some(s)) = (out, this.disk_state_mut()) {
                    s.error = Some(e);
                }
            },
        );
    }

    /// A folder row's Show in file manager. Only a folder inside the agent folder.
    fn disk_reveal(&mut self, path: &str, cx: &mut Context<Self>) {
        // This computer's folder and config: not a remote Host's.
        if self.remote() {
            return;
        }
        let rel = path.to_owned();
        self.bg(
            cx,
            move || {
                let run = || -> anyhow::Result<PathBuf> {
                    let dir = agent_path(&rel)?;
                    ensure!(dir.is_dir(), i18n::arg("gpui.notFolder", "path", &dir.display()));
                    Ok(dir)
                };
                run().map_err(|e| format!("{e:#}"))
            },
            |this, out: Result<PathBuf, String>, cx| match out {
                Ok(dir) => cx.reveal_path(&dir),
                Err(e) => {
                    if let Some(s) = this.disk_state_mut() {
                        s.error = Some(e);
                    }
                }
            },
        );
    }

    /// The tree's keys: Up and Down move the current row. Right opens, Left
    /// closes or goes up. Space opens or closes. Enter opens the flush dialog.
    /// True: the key was the tree's.
    #[allow(dead_code)]
    pub fn key_disk(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        // This computer's folder and config: not a remote Host's.
        if self.remote() {
            return false;
        }
        let Some(s) = self.disk_state() else {
            return false;
        };
        let Some(u) = &s.loaded else { return false };
        let none = HashSet::new();
        let open = s.open.as_ref().unwrap_or(&none);
        let mut rows = Vec::new();
        visible(&u.usage.tree, 0, open, &mut rows);
        let at = rows.iter().position(|(n, _)| n.path == s.cur).unwrap_or(0);
        let n = rows[at].0;
        let (folds, is_open) = (!n.children.is_empty(), open.contains(&n.path));
        let flush = u.info.get(&n.path).map_or(0, |i| i.flush);
        let path = n.path.clone();
        let go: Option<String> = match key {
            "down" => Some(rows[(at + 1).min(rows.len() - 1)].0.path.clone()),
            "up" => Some(rows[at.saturating_sub(1)].0.path.clone()),
            "left" if !(folds && is_open) && !path.is_empty() => Some(parent_of(&path).to_owned()),
            _ => None,
        };
        let busy = s.busy();
        if let Some(to) = go {
            if let Some(s) = self.disk_state_mut() {
                s.cur = to;
            }
        } else if (key == "right" && folds && !is_open)
            || (key == "left" && folds && is_open)
            || (key == "space" && folds)
        {
            self.disk_toggle(&path);
        } else if key == "enter" && flush > 0 && !busy {
            self.disk_ask_flush(&path);
        } else {
            return false;
        }
        cx.notify();
        true
    }

    /// The count on the page's tab: every store's size.
    pub fn count_disk(&self) -> String {
        if self.remote() {
            return self
                .disk_state()
                .and_then(|s| s.host.as_ref())
                .map(|u| size(host_total(u)))
                .unwrap_or_default();
        }
        self.disk_state()
            .and_then(|s| s.loaded.as_ref())
            .map(|u| size(stores_total(u)))
            .unwrap_or_default()
    }

    /// One cell of the page's grid.
    fn disk_cell<T: Styled + ParentElement + FluentBuilder>(
        &self,
        cell: T,
        (grow, basis): (f32, f32),
        first: bool,
        content: AnyElement,
    ) -> T {
        let t = self.tokens;
        let mut d = cell
            .h_full()
            .min_w_0()
            .flex()
            .items_center()
            .overflow_hidden();
        if grow > 0. {
            d = d.flex_1().flex_basis(px(basis));
            d.style().flex_grow = Some(grow);
        } else {
            d = d.w(px(basis)).flex_none();
        }
        d.when(!first, |d| d.border_l_1().border_color(rgb(t.rule)))
            .child(content)
    }

    /// A 40px row on the page's grid: one cell for each column.
    fn disk_row(&self, index: usize, cells: Vec<AnyElement>) -> TableRow {
        self.disk_line(TableRow::new(("disk-row", index), index), index == 1, cells)
    }

    fn disk_line(&self, row: TableRow, header: bool, cells: Vec<AnyElement>) -> TableRow {
        self.grid_line(row)
            .children(
                cells
                    .into_iter()
                    .zip(GRID)
                    .enumerate()
                    .map(|(i, (cell, col))| {
                        if header {
                            self.disk_cell(TableHead::new(("heading", i), i + 1), col, i == 0, cell)
                                .into_any_element()
                        } else {
                            self.disk_cell(TableCell::new(("cell", i), i + 1), col, i == 0, cell)
                                .into_any_element()
                        }
                    }),
            )
    }

    /// The words over a table's columns. The second and `num3` third stand at the right, as numbers do.
    fn disk_cols(&self, words: [&str; 4], num3: bool) -> TableRow {
        let t = self.tokens;
        let head = |text: &str, right: bool| {
            div()
                .size_full()
                .flex()
                .items_center()
                .when(right, |d| d.justify_end())
                .px(px(12.))
                .child(div().truncate().child(text.to_owned()))
                .into_any_element()
        };
        self.disk_row(
            1,
            vec![
                head(words[0], false),
                head(words[1], true),
                head(words[2], num3),
                head(words[3], false),
                div().into_any_element(),
            ],
        )
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(t.text_3))
    }

    /// A cell of a number, at the right.
    fn disk_num(&self, text: String) -> Div {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_end()
            .px(px(12.))
            .whitespace_nowrap()
            .child(text)
    }

    /// The last cell of a row: its buttons at the right, 8 apart.
    fn disk_acts(&self, items: Vec<AnyElement>) -> Div {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(8.))
            .px(px(12.))
            .children(items)
    }

    /// A danger button in a row: quiet, and red under the pointer. With no `run`, it is off limits.
    fn disk_quiet_btn(
        &self,
        id: String,
        word: &str,
        run: Option<stops::Run>,
        cx: &Context<Self>,
    ) -> Button {
        self.set_btn(id, word, Btn::RowDanger, run, cx)
    }

    /// The square of a row's state: in use is the working color, stale the done
    /// color; protected, held and mixed are outlines.
    fn disk_mark(&self, mark: Mark) -> Div {
        let t = self.tokens;
        let d = div().size(px(8.)).flex_none();
        match mark {
            Mark::Use => d.bg(rgb(t.working)),
            Mark::Stale => d.bg(rgb(t.done)),
            Mark::Prot => d.border_1().border_color(rgb(t.text_2)),
            Mark::Held => d.border_1().border_dashed().border_color(rgb(t.text_2)),
            Mark::Mixed => d
                .border_1()
                .border_color(rgb(t.done))
                .child(div().w(px(3.)).h_full().bg(rgb(t.done))),
        }
    }

    /// A Kept picker.
    fn disk_days_picker(
        &self,
        key: &str,
        value: u32,
        choices: &[u32],
        keep_all: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        // The picker's name, and the title of its list.
        let label = match key {
            K_CACHE => tr("disk.auto"),
            K_LEDGER => tr("disk.ledgerKept"),
            K_LOG => tr("disk.sessionLogKept"),
            _ => tr("disk.pruneAge"),
        };
        let options = day_options(value, choices, keep_all);
        self.set_picker(
            key,
            label,
            &kept_words(value),
            false,
            options,
            &value.to_string(),
            cx,
        )
    }

    /// One store row: name, size, kept, count, and the action, if it has one.
    fn disk_store_row(
        &self,
        index: usize,
        name: &str,
        bytes: u64,
        kept: AnyElement,
        counts: Vec<String>,
        action: Option<AnyElement>,
    ) -> AnyElement {
        let t = self.tokens;
        // The first count reads bright, the rest after it.
        let mut count = div()
            .px(px(12.))
            .min_w_0()
            .flex()
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(px(12.))
            .text_color(rgb(t.text_2));
        if let Some(first) = counts.first() {
            count = count.child(
                div()
                    .flex_none()
                    .text_color(rgb(t.text))
                    .child(first.clone()),
            );
        }
        if counts.len() > 1 {
            count = count.child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(format!(" · {}", counts[1..].join(" · "))),
            );
        }
        self.disk_row(
            index,
            vec![
                div()
                    .px(px(12.))
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(name.to_owned())
                    .into_any_element(),
                self.disk_num(size(bytes)).into_any_element(),
                kept,
                count.into_any_element(),
                self.disk_acts(action.into_iter().collect())
                    .into_any_element(),
            ],
        )
        .text_color(rgb(t.text))
        .into_any_element()
    }

    /// The confirm row under the ledger: the rows it takes, the age, Cancel and Prune.
    fn disk_prune_row(
        &self,
        index: usize,
        d: u32,
        rows: Option<u64>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let mut acts = vec![
            self.set_btn(
                "disk-prune-cancel",
                tr("dialog.cancel"),
                Btn::Std,
                Some(Self::press(cx, |this, _, _, cx| {
                    if let Some(s) = this.disk_state_mut() {
                        s.confirm = None;
                    }
                    cx.notify();
                })),
                cx,
            )
            .into_any_element(),
        ];
        if rows.is_some_and(|n| n > 0) {
            acts.push(
                self.stop_btn(
                    "disk-prune-go",
                    Some(Self::press(cx, |this, _, _, cx| {
                        this.disk_prune_run(cx);
                        cx.notify();
                    })),
                    (0., 6.),
                    cx,
                )
                .h(px(28.))
                .flex_none()
                .px(px(12.))
                .rounded(px(6.))
                .text_size(px(13.))
                .whitespace_nowrap()
                .bg(rgb(t.danger))
                .hover(|s| s.bg(rgb(crate::theme::mix(t.danger, 0xffffff, 0.1))))
                .text_color(rgb(t.danger_text))
                .font_weight(FontWeight::SEMIBOLD)
                .child(tr("disk.pruneAction"))
                .into_any_element(),
            );
        }
        self.disk_row(
            index,
            vec![
                div()
                    .px(px(12.))
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("disk.pruneLedger"))
                    .into_any_element(),
                self.disk_num(rows.map(rows_words).unwrap_or_default())
                    .into_any_element(),
                self.disk_days_picker(K_PRUNE_AGE, d, &PRUNE_DAYS, false, cx),
                div().into_any_element(),
                self.disk_acts(acts).into_any_element(),
            ],
        )
        .bg(rgb(t.bg_raised))
        .text_color(rgb(t.text))
        .into_any_element()
    }

    /// The stores table's rows: work folders, the ledger, the session log, the event log.
    fn disk_stores(&self, s: &State, u: &Loaded, cx: &Context<Self>) -> Vec<AnyElement> {
        let busy = s.busy();
        let mut out = Vec::new();
        let root_flush = u.info.get("").map_or(0, |i| i.flush);
        let flush = (root_flush > 0).then(|| {
            self.disk_quiet_btn(
                "disk-flush-all".to_owned(),
                tr("disk.flushButton"),
                (!busy).then(|| {
                    Self::press(cx, |this, _, _, cx| {
                        this.disk_ask_flush("");
                        cx.notify();
                    })
                }),
                cx,
            )
            .into_any_element()
        });
        out.push(self.disk_store_row(
            out.len() + 2,
            tr("disk.workFolders"),
            work_bytes(u),
            self.disk_days_picker(K_CACHE, u.cache_days, &DAYS, true, cx),
            vec![
                many(u.folders, "disk.folders"),
                many(u.can, "disk.canFlush"),
            ],
            flush,
        ));
        if let Some(l) = &u.ledger {
            let can_prune = !busy && s.confirm.is_none();
            let prune = (l.closed > 0 && l.error.is_none()).then(|| {
                self.disk_quiet_btn(
                    "disk-prune".to_owned(),
                    tr("disk.pruneButton"),
                    (can_prune).then(|| {
                        Self::press(cx, |this, _, _, cx| {
                            this.disk_prune_open(7, cx);
                            cx.notify();
                        })
                    }),
                    cx,
                )
                .into_any_element()
            });
            let counts = if l.error.is_some() {
                Vec::new()
            } else {
                vec![many(l.open, "disk.open"), many(l.closed, "disk.closed")]
            };
            out.push(self.disk_store_row(
                out.len() + 2,
                tr("disk.ledger"),
                l.bytes,
                self.disk_days_picker(K_LEDGER, l.days, &DAYS, true, cx),
                counts,
                prune,
            ));
            if let Some((d, rows)) = s.confirm {
                out.push(self.disk_prune_row(out.len() + 2, d, rows, cx));
            }
        }
        out.extend(self.disk_log_rows(
            out.len() + 2,
            u.session_log.as_ref(),
            u.event_log.as_ref(),
            cx,
        ));
        out
    }

    /// The rows of the stores skiffd writes: the session log, then the event log.
    fn disk_log_rows(
        &self,
        index: usize,
        session_log: Option<&Store>,
        event_log: Option<&Store>,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let t = self.tokens;
        let mut out = Vec::new();
        if let Some(x) = session_log {
            out.push(self.disk_store_row(
                index + out.len(),
                tr("disk.sessionLog"),
                x.bytes,
                self.disk_days_picker(K_LOG, x.days, &DAYS, true, cx),
                x.count.map(rows_words).into_iter().collect(),
                None,
            ));
        }
        if let Some(x) = event_log {
            let mut counts: Vec<String> = x
                .count
                .map(|n| many(n, "disk.events"))
                .into_iter()
                .collect();
            if x.reserve > 0 {
                counts.push(fill(tr("disk.reserve"), &[("size", &size(x.reserve))]));
            }
            out.push(
                self.disk_store_row(
                    index + out.len(),
                    tr("disk.eventLog"),
                    x.bytes + x.reserve,
                    // Kept as text: its age is not set here.
                    div()
                        .px(px(12.))
                        .truncate()
                        .text_color(rgb(t.text_2))
                        .child(days(x.days))
                        .into_any_element(),
                    counts,
                    None,
                ),
            );
        }
        out
    }

    fn disk_store_table(&self, stores: Vec<AnyElement>) -> AnyElement {
        let header = self.disk_cols(
            [
                tr("disk.colName"),
                tr("disk.colSize"),
                tr("disk.colKept"),
                tr("disk.colCount"),
            ],
            false,
        );
        table("stores", GRID.len(), header, stores.len())
            .child(body(stores))
            .into_any_element()
    }

    /// A remote Host's page: its head, then its stores. Its file cache is the File cache row.
    fn page_disk_host(&self, s: &State, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = self.tokens;
        let u = s.host.as_ref();
        let mut rows = vec![self.set_head(
            tr("settings.tab.disk"),
            vec![
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(rgb(t.text_3))
                    .child(u.map(|u| size(host_total(u))).unwrap_or_default())
                    .into_any_element(),
            ],
            cx,
        )];
        let mut stores = Vec::new();
        if let Some(u) = u {
            if let Some(cache) = u.cache {
                stores.push(
                    self.disk_store_row(
                        2,
                        tr("disk.fileCache"),
                        cache.bytes,
                        // Kept as text: the Host's cache age is not set here.
                        div()
                            .px(px(12.))
                            .truncate()
                            .text_color(rgb(t.text_2))
                            .child(tr("disk.keepAll"))
                            .into_any_element(),
                        vec![files(cache.images)],
                        None,
                    ),
                );
            }
            stores.extend(self.disk_log_rows(
                stores.len() + 2,
                u.session_log.as_ref(),
                u.event_log.as_ref(),
                cx,
            ));
        }
        rows.push(self.disk_store_table(stores));
        rows.extend(s.error.iter().map(|e| self.set_error(e)));
        rows
    }

    /// The Folder row on the tree's grid: its path takes the three middle columns.
    fn disk_folder_row(&self, f: &FolderRow) -> AnyElement {
        let t = self.tokens;
        div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(rgb(t.rule))
            .text_size(px(13.))
            .child(
                self.disk_cell(
                    div(),
                    GRID[0],
                    true,
                    div()
                        .px(px(12.))
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(tr("skipper.folder"))
                        .into_any_element(),
                ),
            )
            .child(
                self.disk_cell(
                    div(),
                    (GRID[3].0, GRID[1].1 + GRID[2].1),
                    false,
                    div()
                        .px(px(16.))
                        .truncate()
                        .font_family("JetBrains Mono")
                        .child(f.configured.clone())
                        .into_any_element(),
                ),
            )
            .child(self.disk_cell(div(), GRID[4], false, div().into_any_element()))
            .into_any_element()
    }

    /// The tree's one row before the first count ends: the running totals.
    fn disk_counting_row(&self, s: &State) -> AnyElement {
        let t = self.tokens;
        let run = s.counting.as_deref();
        let shown = run.and_then(|r| r.shown.get());
        let name = shown
            .map(|f| format!("{}/", f.rsplit('/').next().unwrap_or(f)))
            .unwrap_or_default();
        let bytes = run
            .filter(|r| r.shown.get().is_some())
            .map(|r| size(r.progress.now().bytes))
            .unwrap_or_default();
        self.disk_row(
            2,
            vec![
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(12.))
                    .child(div().size(px(16.)).flex_none())
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family("JetBrains Mono")
                            .child(name),
                    )
                    .into_any_element(),
                self.disk_num(bytes).into_any_element(),
                div().into_any_element(),
                div()
                    .px(px(12.))
                    .truncate()
                    .text_size(px(12.))
                    .child(run.map(phase).unwrap_or_default())
                    .into_any_element(),
                div().into_any_element(),
            ],
        )
        .text_color(rgb(t.text_dim))
        .into_any_element()
    }

    /// One row of the tree: name, size, can flush, state, and Flush or the reason there is none.
    fn disk_tree_row(
        &self,
        index: usize,
        s: &State,
        u: &Loaded,
        n: &Node,
        depth: usize,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let busy = s.busy();
        let path = n.path.clone();
        let root = path.is_empty();
        let cur = path == s.cur;
        let folds = !n.children.is_empty();
        let is_open = s.open.as_ref().is_some_and(|o| o.contains(&path));
        let info = u.info.get(&path);
        let flush = info.map_or(0, |i| i.flush);
        let group = SharedString::from(format!("disk-row:{path}"));

        let mut name = div()
            .size_full()
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(12. + depth as f32 * 16.))
            .pr(px(12.));
        if folds {
            let fold = path.clone();
            name = name.child(
                Button::new(SharedString::from(format!("disk-chev:{path}")))
                    .focusable(false)
                    .accessibility_label(if is_open { i18n::tr("gpui.fold") } else { i18n::tr("gpui.unfold") })
                    .size(px(16.))
                    .flex_none()
                    .child(
                        svg()
                            .path(icons::path("chevron"))
                            .size(px(12.))
                            .text_color(rgb(t.text_3))
                            .when(!is_open, |s| {
                                s.with_transformation(Transformation::rotate(gpui::radians(
                                    -std::f32::consts::FRAC_PI_2,
                                )))
                            }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.disk_toggle(&fold);
                        cx.notify();
                    })),
            );
        } else {
            name = name.child(div().size(px(16.)).flex_none());
        }
        name = name.child(
            div()
                .min_w_0()
                .truncate()
                .font_family("JetBrains Mono")
                .when(root, |d| d.font_weight(FontWeight::SEMIBOLD))
                .child(n.name.clone()),
        );

        let can = if flush > 0 {
            self.disk_num(size(flush))
                .font_weight(FontWeight::SEMIBOLD)
                .when(busy, |d| d.text_color(rgb(t.text_dim)))
        } else {
            self.disk_num("—".to_owned()).text_color(rgb(t.text_dim))
        };

        // A Skipper folder whose project or fleet is gone says so in the label's place.
        let label = if u.gone.contains(&path) {
            if path.starts_with("fleets/") {
                tr("disk.fleetGone").to_owned()
            } else {
                tr("disk.projectGone").to_owned()
            }
        } else {
            info.map(|i| i.label.clone()).unwrap_or_default()
        };
        let state = div()
            .size_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .text_size(px(12.))
            .child(self.disk_mark(info.map_or(Mark::Stale, |i| i.mark)))
            .child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .text_color(rgb(t.text_2))
                    .child(info.map(|i| i.text.clone()).unwrap_or_default()),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(t.text_dim))
                    .child(label),
            );

        let mut acts: Vec<AnyElement> = Vec::new();
        if flush > 0 {
            let ask = path.clone();
            acts.push(
                self.disk_quiet_btn(
                    format!("disk-flush:{path}"),
                    tr("disk.flushButton"),
                    (!busy).then(|| {
                        Self::press(cx, move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.disk_ask_flush(&ask);
                            cx.notify();
                        })
                    }),
                    cx,
                )
                .into_any_element(),
            );
        } else {
            acts.push(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .text_size(px(12.))
                    .text_color(rgb(t.text_dim))
                    .child(info.map(|i| i.idle.clone()).unwrap_or_default())
                    .into_any_element(),
            );
        }
        if n.dir {
            let show = path.clone();
            acts.push(
                self.tip(
                    self.stop_btn(
                        format!("disk-reveal:{path}"),
                        Some(Self::press(cx, move |this, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(s) = this.disk_state_mut() {
                                s.cur = show.clone();
                            }
                            this.disk_reveal(&show, cx);
                            cx.notify();
                        })),
                        (0., 6.),
                        cx,
                    )
                    .accessibility_label(tr("menu.showInFileManager"))
                    .size(px(28.))
                    .flex_none()
                    .rounded(px(6.))
                    .bg(t.btn_fill())
                    .hover(|s| s.bg(rgba_of(t.text, 0.14)))
                    .child(
                        svg()
                            .path(icons::path("indicators-square-arrow-out-up-right"))
                            .size(px(14.))
                            .text_color(rgb(t.text)),
                    ),
                    tr("menu.showInFileManager"),
                )
                .into_any_element(),
            );
        }
        // Flush shows on the current row, a hovered row and the agent folder's row.
        let acts = self.disk_acts(acts).when(!(cur || root), |d| {
            d.invisible().group_hover(group.clone(), |s| s.visible())
        });

        let click = path.clone();
        let dir = n.dir;
        self.disk_line(
            TableRow::new(group.clone(), index),
            false,
            vec![
                name.into_any_element(),
                self.disk_num(size(n.bytes)).into_any_element(),
                can.into_any_element(),
                state.into_any_element(),
                acts.into_any_element(),
            ],
        )
        .group(group)
        .relative()
        .text_color(rgb(if busy { t.text_dim } else { t.text }))
        .when(cur, |d| {
            d.bg(t.row_sel()).child(
                div()
                    .absolute()
                    .top(px(0.))
                    .left(px(0.))
                    .w(px(2.))
                    .h_full()
                    .bg(rgb(t.sel_bar)),
            )
        })
        .when(!cur, |d| d.hover(|s| s.bg(rgb(t.bg_raised))))
        // The current row is the tree's one stop: it has the tree's keys.
        .when(cur, |d| {
            d.child(self.stop(ROWS, stops::Kind::Own, 0., 0., cx))
        })
        // A click makes the row current, and opens a file. A double click opens or closes a folder.
        .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
            this.stop_take(ROWS);
            if let Some(s) = this.disk_state_mut() {
                s.cur = click.clone();
            }
            if e.click_count() == 2 {
                this.disk_toggle(&click);
            } else if !dir {
                this.disk_open_file(&click, cx);
            }
            cx.notify();
        }))
        .into_any_element()
    }

    /// The page: its head, the stores, the Folder row, the tree, and the status line.
    pub fn page_disk(&self, _window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = self.tokens;
        let Some(s) = self.disk_state() else {
            return vec![self.set_head(tr("settings.tab.disk"), Vec::new(), cx)];
        };
        if self.remote() {
            return self.page_disk_host(s, cx);
        }
        let u = s.loaded.as_ref();
        // While it counts, the head shows the running totals. Then: every store's size.
        let total = match (&s.counting, u) {
            (Some(run), _) => counting_line(run),
            (None, Some(u)) => size(stores_total(u)),
            (None, None) => String::new(),
        };
        let mut rows = vec![self.set_head(
            tr("settings.tab.disk"),
            vec![
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(rgb(t.text_3))
                    .child(total)
                    .into_any_element(),
            ],
            cx,
        )];
        let stores = u
            .filter(|_| s.counting.is_none())
            .map(|u| self.disk_stores(s, u, cx))
            .unwrap_or_default();
        rows.push(self.disk_store_table(stores));
        rows.push(self.set_band(tr("disk.workFolders"), "", Vec::new()));
        if let Some(f) = &s.folder {
            rows.push(self.disk_folder_row(f));
            if let Some(why) = &f.why {
                rows.push(self.set_error(why));
            }
        }
        let header = self.disk_cols(
            [
                tr("disk.colName"),
                tr("disk.colSize"),
                tr("disk.colCanFlush"),
                tr("disk.colState"),
            ],
            true,
        );

        // The tree scrolls under its column heads: the status line stays at the bottom.
        let rows_in_tree = match u {
            None => vec![self.disk_counting_row(s)],
            Some(u) => {
                let none = HashSet::new();
                let open = s.open.as_ref().unwrap_or(&none);
                let mut shown = Vec::new();
                visible(&u.usage.tree, 0, open, &mut shown);
                shown
                    .into_iter()
                    .enumerate()
                    .map(|(i, (n, depth))| self.disk_tree_row(i + 2, s, u, n, depth, cx))
                    .collect()
            }
        };
        let count = rows_in_tree.len();
        let tree = div()
            .id("set-disk-tree")
            .flex()
            .flex_col()
            .child(body(rows_in_tree));
        rows.push(
            table("folders", GRID.len(), header, count)
                .flex_1()
                .min_h(px(200.))
                .child(self.set_scroller("disk-tree", div().flex_1().min_h(px(160.)), tree))
                .into_any_element(),
        );

        let nothing =
            u.is_some_and(|u| s.counting.is_none() && u.info.get("").map_or(0, |i| i.flush) == 0);
        let status = s
            .flushing
            .clone()
            .or_else(|| s.removed.clone())
            .or_else(|| nothing.then(|| tr("disk.nothing").to_owned()));
        let mut errors: Vec<String> = s.error.iter().cloned().collect();
        if let Some(u) = u {
            if let Some(e) = &u.usage.ledger_error {
                errors.push(fill(tr("disk.ledgerError"), &[("error", e)]));
            }
            if !u.usage.daemon {
                errors.push(tr("disk.noDaemon").to_owned());
            }
            if u.usage.unreadable > 0 {
                errors.push(fill(
                    tr("disk.unreadable"),
                    &[("files", &files(u.usage.unreadable))],
                ));
            }
        }
        if let Some(text) = status {
            let added = s.flushing.is_none() && s.removed.is_some();
            rows.push(
                div()
                    .h(px(40.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    // The last line of the foot has no rule under it.
                    .when(!errors.is_empty(), |d| {
                        d.border_b_1().border_color(rgb(t.rule))
                    })
                    .text_size(px(12.))
                    .text_color(rgb(t.text_3))
                    .when(added, |d| {
                        d.child(div().size(px(8.)).flex_none().bg(rgb(t.ok)))
                    })
                    .child(div().min_w_0().truncate().child(text))
                    .into_any_element(),
            );
        }
        rows.extend(errors.iter().map(|e| self.set_error(e)));
        rows
    }
}
