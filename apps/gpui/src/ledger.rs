//! The Ledger: Skipper's tasks, in a panel at the right of its pane, as
//! `workspace/ledger.ts` of the desktop app has it. It shows while a
//! Skipper's pane is the one pane on screen, or the left pane of its Skipper
//! split. Maximize hides it.
//!
//! Three sections, each shown when it has work: Working, Open and Finished.
//! A plan is a head row with its tasks under it. A row that needs the person
//! turns amber. A click on a row opens its pane or its result. The panel
//! reads local work from the ledger and remote work through the Host API.
//!
//! The Skipper split (`workspace/skipperSplit.ts`): the Skipper's pane at
//! the left and one child pane at the right. It is a view: no group is made.
use crate::i18n;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    hash::{Hash, Hasher},
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{AppContext, Bounds, Context, Pixels, Point, ScrollHandle, Window};
use skiff_client::{
    ledger::{self, Row},
    schedule::Summary,
};
use skiff_core::{
    group::{Layout, SplitDir},
    session::{Role, SessionInfo, SessionState},
};

use self::model::{Index, Input, Look, St, Target, Unit};
use crate::{Keys, Workspace, store};

mod children;
mod model;
mod panel;
mod remote;
mod pick;
mod series;
mod work;
pub(crate) use series::countdown;

pub(crate) use pick::K_WORKTREE;

pub use work::is_work_key;

/// The panel's default width, and the width of its rail of views.
pub const WIDTH: f32 = 360.;
pub const RAIL: f32 = 40.;
/// In a narrow window the panel gives room to the panes: the width the
/// panes keep, and the least width that holds the panel's head. With less
/// room the open panel covers the right of the panes.
pub(crate) const PANES: f32 = 320.;
pub(crate) const LEAST: f32 = 260.;

const FOLD_KEY: &str = "skiff.ledgerFolded";
const TAB_KEY: &str = "skiff.ledgerTab";
const ALL_KEY: &str = "skiff.ledgerAllWork";

/// A row goes to its new place, and a row comes or goes: `--motion-move`
/// and `--motion-fade` of the desktop app.
pub const MOVE: Duration = Duration::from_millis(120);
pub const FADE: Duration = Duration::from_millis(100);
/// After this, a redraw shows the rows with no motion.
const SETTLED: Duration = Duration::from_millis(400);
/// The time to a schedule's next run moves with no change of the ledger.
const CLOCK: Duration = Duration::from_secs(30);

/// A Skipper's split: its child, and the tree of its two panes. Closed, it
/// keeps its tree: the divider and the child's place come back on the next open.
struct Split {
    child: Option<String>,
    layout: Layout,
}

/// The Skipper at the left, the child at the right, half each.
fn pair(sk: &str, child: &str) -> Layout {
    Layout::Split {
        dir: SplitDir::Row,
        ratio: 0.5,
        a: Box::new(Layout::Pane {
            session: sk.to_owned(),
        }),
        b: Box::new(Layout::Pane {
            session: child.to_owned(),
        }),
    }
}

/// `layout` with `new` in the pane of `old`.
fn swapped(layout: &Layout, old: &str, new: &str) -> Layout {
    match layout {
        Layout::Pane { session } => Layout::Pane {
            session: if session == old { new } else { session }.to_owned(),
        },
        Layout::Split { dir, ratio, a, b } => Layout::Split {
            dir: *dir,
            ratio: *ratio,
            a: Box::new(swapped(a, old, new)),
            b: Box::new(swapped(b, old, new)),
        },
    }
}

/// Where the rows stood at the last draw, and what the change to this draw
/// moves: `ledgerMotion.ts` of the desktop app.
#[derive(Default)]
pub struct Motion {
    /// The list was on screen at the last draw, so a change can move.
    drawn: bool,
    tops: HashMap<String, f32>,
    /// The tasks of the last draw, for the rows that leave.
    prev: Option<Rc<Projection>>,
    /// Counts the changes: each one starts its own motion.
    pub seq: u64,
    at: Option<Instant>,
    /// A row that stays: how far it was from its new place.
    pub moved: HashMap<String, f32>,
    /// A new row: it fades in.
    pub fresh: HashSet<String>,
    /// A row that left: it fades out where it stood.
    pub ghosts: Vec<(String, f32)>,
    pub ghost_view: Option<Rc<Projection>>,
}

impl Motion {
    /// The rows of this draw, each with its top. A change from the last
    /// draw starts a motion.
    pub fn step(&mut self, now: Vec<(String, f32)>, view: Rc<Projection>, loaded: bool) {
        let next: HashMap<String, f32> = now.into_iter().collect();
        if next != self.tops {
            if self.drawn && loaded {
                self.seq += 1;
                self.at = Some(Instant::now());
                self.moved = next
                    .iter()
                    .filter_map(|(k, y)| {
                        let old = self.tops.get(k).filter(|old| *old != y)?;
                        Some((k.clone(), old - y))
                    })
                    .collect();
                self.fresh = next
                    .keys()
                    .filter(|k| !self.tops.contains_key(*k))
                    .cloned()
                    .collect();
                self.ghosts = self
                    .tops
                    .iter()
                    .filter(|(k, _)| !next.contains_key(*k))
                    .map(|(k, y)| (k.clone(), *y))
                    .collect();
                self.ghost_view = self.prev.take();
            }
            self.tops = next;
        }
        self.prev = Some(view);
        self.drawn = loaded;
    }

    /// A motion runs, or ended a moment ago.
    pub fn live(&self) -> bool {
        self.at.is_some_and(|at| at.elapsed() < SETTLED)
    }
}

/// The owner of the Skiff agent's rows.
const GRAND: &str = ledger::GRAND;

/// The view on screen.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tab {
    Tasks,
    Schedules,
    Changes,
    Files,
}

/// A control of the head that Tab gives the keys to.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stop {
    Tasks,
    Schedules,
    Changes,
    Files,
    /// Refresh, in the head of Changes and Files.
    Refresh,
    Scope,
    Need,
    Add,
    Back,
    More,
    Field(&'static str),
    Control(usize),
}

/// The mark at the start of a row.
pub enum Mark {
    /// The face of the Skipper a hand-off went to, by scope.
    Face(String),
    /// A project's letters in its color, by project name.
    Tag(String),
    /// A state's icon: "working", "needs", "done", "closed" or "none".
    State(&'static str),
}

/// One 28px row of the Tasks tab.
pub struct Line {
    pub uid: String,
    pub title: String,
    /// The pane name, or the word that says what the row needs.
    pub label: String,
    pub st: St,
    pub need: bool,
    /// A plan or a hand-off: the row that holds other rows.
    pub head: bool,
    /// 0 at the top, 1 under a plan or a hand-off, 2 under a hand-off in a plan.
    pub depth: u8,
    pub fin: bool,
    /// "done/all" of a plan's or a hand-off's tasks.
    pub count: Option<String>,
    /// Its live pane.
    pub pane: Option<String>,
    pub click: Option<Target>,
    pub icon: Option<Target>,
    pub mark: Mark,
}

/// A line of the Schedules tab.
enum Sched<'a> {
    /// An owner's header: its scope and the count.
    Head(&'a str, usize),
    Row(&'a Summary),
}

/// An item of the list.
pub enum Item {
    Sec(&'static str),
    Note(String),
    Line(Line),
}

/// What the Tasks tab shows for one scope.
pub struct Projection {
    pub items: Vec<Item>,
    /// The tasks of open work that need the person.
    pub need: usize,
    /// The items of the view: a plan counts as one.
    pub units: usize,
}

/// One watched open task for a Skipper or Admiral.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WatchedTask {
    pub uid: String,
    pub title: String,
}

/// Hover tooltip lines for a Skipper's watched tasks.
fn watch_label(s: &SessionInfo, tasks: &[WatchedTask]) -> Option<(String, String)> {
    if tasks.is_empty() {
        return None;
    }
    let mut word = i18n::watching_count(tasks.len());
    let mut tip = tasks
        .iter()
        .map(|t| {
            if t.title.is_empty() {
                t.uid.as_str()
            } else {
                t.title.as_str()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    if let Some(reason) = s.watch.as_ref().and_then(crate::side::held_reason) {
        let delay = i18n::delivery_delayed();
        word = format!("{word} · {delay}");
        tip = format!("{delay} — {reason}\n{tip}");
    }
    Some((word, tip))
}

fn active_watch(s: &SessionInfo) -> bool {
    s.state != SessionState::Done
        && s.agent_exit.is_none()
        && s.watch.as_ref().is_some_and(|w| !crate::side::watcher_error(w))
}

/// The counts of the rows, for the tree and the commands.
#[derive(Default)]
struct Summed {
    work_titles: HashMap<String, String>,
    /// Sent tasks per owner, for the tree's working sailboat badge.
    sent: HashMap<String, usize>,
    /// Watched (sent or pending) open tasks per owner, in Tasks display order,
    /// deduplicated by uid.
    watched: HashMap<String, Vec<WatchedTask>>,
    need: usize,
    /// By owner: the tasks that need the person.
    owners: HashMap<String, usize>,
    /// The live panes of the Skiff agent's own rows, in Ledger order.
    own_panes: Vec<String>,
}

/// What one set of inputs gives. It is made again when an input changes.
struct Cached {
    sig: u64,
    /// The rows with their buckets, from the sessions.
    rows: Vec<Row>,
    summed: Summed,
    views: HashMap<Option<String>, Rc<Projection>>,
}

/// One read of the ledger file.
struct Read {
    stamp: String,
    rows: Vec<Row>,
    results: HashSet<String>,
    error: Option<String>,
    schedules: Option<Result<Vec<Summary>, String>>,
}

pub struct Ledger {
    rows: Vec<Row>,
    source: Option<std::sync::Arc<skiff_client::host::HostConnection>>,
    preview: Option<remote::ResultPreview>,
    /// Result availability belongs to the same Host and snapshot as the rows.
    results: HashSet<String>,
    error: Option<String>,
    loaded: bool,
    generation: u64,
    /// What the last read saw: the file's stamp and the tab.
    stamp: String,
    reading: bool,
    polling: Option<u64>,
    pub(crate) editor: crate::settings::schedules::State,
    list_scroll: Option<ScrollHandle>,
    pub folded: bool,
    /// The width the panes and the panel share, and the window's width, from the last frame.
    pub room: Cell<f32>,
    pub wide: Cell<f32>,
    /// The chosen width of the open panel, with its rail.
    pub width: f32,
    /// The open workspace does not filter the rows.
    all_work: bool,
    has_schedules: bool,
    /// The view on screen, and the view the person chose: while the chosen
    /// view cannot show, the first view that can takes its place.
    tab: Tab,
    want: Tab,
    /// The Changes and Files views.
    pub(crate) work: work::Work,
    /// The lit row's key: a row's uid, or `sc:<uid>` for a schedule.
    pub(crate) lit: Option<String>,
    /// The head control with the keys.
    pub(crate) stop: Option<Stop>,
    /// The Skipper whose view is on screen, by session.
    view: Option<String>,
    /// Each Skipper's split.
    splits: HashMap<String, Split>,
    /// Each Skipper's tab, scroll places and lit row, by Host and scope, for
    /// when its view comes back.
    views: HashMap<String, (Tab, Point<Pixels>, Option<Point<Pixels>>, Option<String>)>,
    children: Option<children::List>,
    /// The split of the last run is back, or there was none.
    restored: bool,
    born: Instant,
    /// The split in this Host's saved place.
    pub(crate) saved: String,
    /// The last read of the schedules.
    clock: Instant,
    /// The row that needs the person, when the count is pressed: it flashes.
    pub flash: Option<(String, u64, Instant)>,
    pub motion: RefCell<Motion>,
    /// The preview a row opened: the panel stays beside it.
    ours: Option<u64>,
    scroll: ScrollHandle,
    sig: Cell<u64>,
    cache: RefCell<Option<Cached>>,
}

impl Ledger {
    /// The rows of the last read.
    pub(crate) fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn new() -> Self {
        Self {
            rows: Vec::new(),
            source: None,
            preview: None,
            results: HashSet::new(),
            error: None,
            loaded: false,
            generation: 0,
            stamp: String::new(),
            reading: false,
            polling: None,
            editor: Default::default(),
            list_scroll: None,
            views: HashMap::new(),
            folded: store::get(FOLD_KEY).as_deref() == Some("1"),
            room: Cell::new(f32::MAX),
            wide: Cell::new(f32::MAX),
            width: crate::edge::saved(crate::edge::LEDGER_KEY, WIDTH),
            all_work: store::get(ALL_KEY).as_deref() == Some("1"),
            has_schedules: true,
            tab: Tab::from_stored(store::get(TAB_KEY).as_deref()),
            want: Tab::from_stored(store::get(TAB_KEY).as_deref()),
            work: Default::default(),
            lit: None,
            stop: None,
            view: None,
            splits: HashMap::new(),
            children: None,
            restored: false,
            born: Instant::now(),
            saved: String::new(),
            clock: Instant::now(),
            flash: None,
            motion: RefCell::new(Motion::default()),
            ours: None,
            scroll: ScrollHandle::new(),
            sig: Cell::new(0),
            cache: RefCell::new(None),
        }
    }
}

/// Reads the ledger when its file changed since `old`. `None`: no change.
fn read(old: &str, all: &[SessionInfo]) -> Option<Read> {
    let fail = |e: anyhow::Error| format!("{e:#}");
    let failed = |message: String| {
        let stamp = format!("error:{message}");
        (stamp != old).then(|| Read {
            stamp,
            rows: Vec::new(),
            results: HashSet::new(),
            error: Some(message),
            schedules: None,
        })
    };
    let file = match ledger::path() {
        Ok(f) => f,
        Err(e) => return failed(fail(e)),
    };
    let stamp = if file.exists() {
        ledger::stamp(&file)
    } else {
        "none".to_owned()
    };
    if stamp == old {
        return None;
    }
    let rows = match ledger::panel(&file) {
        Ok(r) => r,
        Err(e) => return failed(fail(e)),
    };
    // A result shows only when a read of it would pass: inside the ledger's
    // folder, or under the person's home folder on this computer.
    let home = dirs::home_dir();
    // Both tabs show the scoped count, even before Schedules first opens.
    let schedules = crate::settings::schedules::read_list(all);
    let runs = schedules
        .as_ref()
        .into_iter()
        .flatten()
        .flat_map(|s| &s.runs)
        .flat_map(|r| std::iter::once(&r.row).chain(&r.kids));
    let results = rows
        .iter()
        .chain(runs)
        .filter(|r| {
            r.result_path
                .as_deref()
                .is_some_and(|p| ledger::result_file(&file, p, home.as_deref()).is_ok())
        })
        .map(|r| r.uid.clone())
        .collect();
    Some(Read {
        stamp,
        rows,
        results,
        error: None,
        schedules: Some(schedules),
    })
}

/// "done/all" of a hand-off's or a plan's tasks.
fn progress(kids: &[Look]) -> Option<String> {
    (!kids.is_empty()).then(|| {
        format!(
            "{}/{}",
            kids.iter().filter(|k| k.st == St::Done).count(),
            kids.len()
        )
    })
}

impl Workspace {
    // ---- The rows ----

    /// Starts the reads: now, and then when the file changed.
    pub(super) fn ledger_start(&mut self, cx: &mut Context<Self>) {
        self.sync_ledger_source();
        let route = self.hosts.generation;
        if self.ledger.polling == Some(route) {
            return;
        }
        self.ledger.polling = Some(route);
        self.ledger.reading = false;
        self.ledger.stamp.clear();
        cx.spawn(async move |this, cx| {
            loop {
                if !matches!(
                    this.update(cx, |view, cx| view.with_host(route, |v| v.ledger_poll(cx))),
                    Ok(Some(()))
                ) {
                    break;
                }
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
        })
        .detach();
    }

    pub(crate) fn refresh_schedule_runs(&mut self) {
        self.ledger.stamp.clear();
    }

    /// Accepted reads and source changes advance the generation. Clearing
    /// the in-flight flag after an unchanged stamp needs no frame.
    fn ledger_poll_job<T: Send + 'static>(
        &self,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let route = self.hosts.generation;
        let task = cx.background_spawn(async move { work() });
        cx.spawn(async move |this, cx| {
            let value = task.await;
            let _ = this.update(cx, |view, cx| {
                view.with_host(route, |view| {
                    if !view.hosts.down {
                        let before = view.ledger.generation;
                        done(view, value, cx);
                        if view.ledger.generation != before {
                            cx.notify();
                        }
                    }
                });
            });
        })
        .detach();
    }

    fn ledger_poll(&mut self, cx: &mut Context<Self>) {
        let before = self.ledger.generation;
        self.sync_ledger_source();
        if self.ledger.generation != before {
            cx.notify();
        }
        if self.hosts.down || self.ledger.reading {
            return;
        }
        if self.ledger.tab == Tab::Schedules && self.ledger.clock.elapsed() >= CLOCK {
            self.ledger.stamp.clear();
        }
        if self.remote() {
            return self.read_remote_ledger(cx);
        }
        let asked = self.ledger.editor.asked;
        self.ledger.reading = true;
        let old = self.ledger.stamp.clone();
        let all: Vec<SessionInfo> = self.screens.iter().map(|s| s.info.clone()).collect();
        self.ledger_poll_job(
            cx,
            move || read(&old, &all),
            move |this, got, cx| {
                let l = &mut this.ledger;
                l.reading = false;
                let Some(got) = got else { return };
                l.stamp = got.stamp;
                l.rows = got.rows;
                l.results = got.results;
                l.error = got.error;
                l.loaded = true;
                l.generation += 1;
                if got.schedules.is_some() {
                    l.clock = Instant::now();
                }
                if let Some(list) = got.schedules {
                    if asked == l.editor.asked {
                        this.apply_schedule_list(list, cx);
                    } else {
                        // An edit or a newer read overtook the poll.
                        l.stamp.clear();
                    }
                }
            },
        );
    }

    /// The name of a session's pane, as `taskTitle` gives it.
    pub(crate) fn task_title(&self, s: &SessionInfo) -> String {
        if s.coordinator {
            return self.main_name.clone();
        }
        if let Some(scope) = Self::skipper_scope(s) {
            return format!("{} · {}", self.skipper_word, model::scope_name(scope));
        }
        self.find(&s.id)
            .map(|i| self.screens[i].name())
            .unwrap_or_default()
    }

    // ---- For Mission control ----

    /// The rows, each with its bucket, as the panel files them.
    pub(crate) fn mission_rows(&self) -> Vec<Row> {
        self.ledger_with(|_, c| {
            let mut rows = c.rows.clone();
            // A pane on another daemon cannot identify a Crew card here.
            for row in rows.iter_mut().filter(|row| row.elsewhere) {
                row.pane_id = None;
            }
            rows
        })
    }

    /// A row's title, as the panel shows it.
    pub(crate) fn row_title(r: &Row) -> String {
        model::title_of(r)
    }

    /// Where a task stands, in the panel's words, and whether it needs the person.
    pub(crate) fn mission_state(&self, uid: &str) -> Option<(String, bool)> {
        self.ledger_with(|this, c| {
            this.ledger_input(&c.rows, |input, ix| {
                // Mission shows the card's task even outside the panel filter.
                let state = input.look(*ix.by_uid.get(uid)?).st;
                Some(match state.need() {
                    Some(word) => (word.to_owned(), true),
                    None => (format!("{state:?}").to_lowercase(), false),
                })
            })
        })
    }

    /// True when `s` is a live session with an active, non-failing watcher for `owner`.
    pub(crate) fn session_watching(&self, s: &SessionInfo, owner: &str) -> bool {
        // A hold delays delivery. The registration still follows tasks.
        active_watch(s) && !(owner == GRAND && self.hosts.down)
    }

    /// True when `owner`'s Skipper (or Admiral for `grand`) is running with an active watcher.
    pub(crate) fn owner_watching(&self, owner: &str) -> bool {
        let idx = if owner == GRAND {
            self.admiral()
        } else {
            self.skipper_of(owner)
        };
        idx.is_some_and(|i| self.session_watching(&self.screens[i].info, owner))
    }

    /// The watched open tasks for `owner` on this Host, deduplicated by uid.
    pub(crate) fn watched_tasks(&self, owner: &str) -> Vec<WatchedTask> {
        if !self.ledger.loaded {
            return Vec::new();
        }
        self.ledger_with(|_, c| c.summed.watched.get(owner).cloned().unwrap_or_default())
    }

    /// The Skippers list and Mission use the same count and hold reason.
    pub(crate) fn watching_status(&self, s: &SessionInfo, owner: &str) -> Option<(String, String)> {
        if !self.session_watching(s, owner) {
            return None;
        }
        watch_label(s, &self.watched_tasks(owner))
    }

    /// The current Host can show the row's result.
    pub(crate) fn mission_result(&self, uid: &str) -> bool {
        self.ledger.results.contains(uid)
    }

    /// The projects of the open workspace, unless All work is on.
    fn ledger_scope(&self) -> Option<HashSet<String>> {
        if self.workspace.is_none() || self.ledger.all_work {
            return None;
        }
        Some(
            self.projects
                .iter()
                .filter(|p| self.shows(p))
                .map(|p| p.name.clone())
                .collect(),
        )
    }

    /// What the projection reads, as one number: the rows, the view, and the
    /// fields of each row's session.
    fn ledger_sig(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.ledger.generation.hash(&mut h);
        self.main_name.hash(&mut h);
        self.skipper_word.hash(&mut h);
        if let Some(scope) = self.ledger_scope() {
            let mut names: Vec<&String> = scope.iter().collect();
            names.sort();
            names.hash(&mut h);
        }
        for p in &self.projects {
            (&p.name, &p.fleet).hash(&mut h);
        }
        let by_id: HashMap<&str, usize> = self
            .screens
            .iter()
            .enumerate()
            .map(|(i, s)| (s.info.id.as_str(), i))
            .collect();
        for r in &self.ledger.rows {
            let Some(&i) = r.pane_id.as_deref().and_then(|p| by_id.get(p)) else {
                continue;
            };
            let s = &self.screens[i];
            (
                i,
                s.info.state as u8,
                s.info.started_at,
                s.info.agent_exit,
                s.name(),
            )
                .hash(&mut h);
        }
        h.finish()
    }

    /// Runs `f` on what the rows give now. The rows are filed again only
    /// when an input changed.
    fn ledger_with<T>(&self, f: impl FnOnce(&Self, &mut Cached) -> T) -> T {
        let sig = self.ledger.sig.get();
        let mut slot = self.ledger.cache.borrow_mut();
        if slot.as_ref().is_none_or(|c| c.sig != sig) {
            let mut rows = self.ledger.rows.clone();
            if !self.remote() {
                let all: Vec<SessionInfo> = self.screens.iter().map(|s| s.info.clone()).collect();
                ledger::mark_live(Path::new(&self.socket), Some(&all), &mut rows);
            }
            let mut cached = Cached {
                sig,
                rows,
                summed: Summed::default(),
                views: HashMap::new(),
            };
            cached.summed = self.ledger_sum(&cached.rows);
            *slot = Some(cached);
        }
        f(self, slot.as_mut().expect("the cache was just filled"))
    }

    /// Calls `f` with the model's input over `rows`.
    fn ledger_input<T>(&self, rows: &[Row], f: impl FnOnce(&Input, &Index) -> T) -> T {
        let sessions: HashMap<&str, &SessionInfo> = self
            .screens
            .iter()
            .map(|s| (s.info.id.as_str(), &s.info))
            .collect();
        let scope = self.ledger_scope();
        let projects: Vec<(String, Option<String>)> = self
            .projects
            .iter()
            .map(|p| (p.name.clone(), p.fleet.clone()))
            .collect();
        let title = |s: &SessionInfo| self.task_title(s);
        let input = Input {
            rows,
            sessions: &sessions,
            title: &title,
            skipper_word: &self.skipper_word,
            scope: scope.as_ref(),
            projects: &projects,
        };
        f(&input, &Index::new(rows))
    }

    /// Collects watched (sent or pending) open tasks for `owner` from `us` in
    /// Tasks display order (Working, then Open), deduplicated by uid.
    fn collect_watched(
        us: &[Unit],
        rows: &[Row],
        owner: &str,
    ) -> (Vec<WatchedTask>, usize) {
        let x = model::sections(us, rows);
        let mut seen = HashSet::new();
        let mut watched = Vec::new();
        let mut sent = 0usize;
        for u in x.working.iter().chain(&x.open) {
            for l in u.look.iter().chain(u.kids.iter()).flat_map(model::flat) {
                let r = &rows[l.row];
                if r.owner == owner
                    && matches!(l.st, St::Sent | St::Pending)
                    && seen.insert(r.uid.as_str())
                {
                    if l.st == St::Sent {
                        sent += 1;
                    }
                    watched.push(WatchedTask {
                        uid: r.uid.clone(),
                        title: model::title_of(r),
                    });
                }
            }
        }
        (watched, sent)
    }

    /// One count pass over every row of the view, whatever its owner.
    fn ledger_sum(&self, rows: &[Row]) -> Summed {
        self.ledger_input(rows, |input, ix| {
            let us = input.units(ix, None);
            let mut out = Summed {
                work_titles: crate::side::work_titles(rows),
                ..Summed::default()
            };
            for l in model::open_looks(&us) {
                if l.st.need().is_some() {
                    out.need += 1;
                    *out.owners.entry(rows[l.row].owner.clone()).or_default() += 1;
                }
            }
            let (grand_watched, grand_sent) = Self::collect_watched(&us, rows, GRAND);
            if !grand_watched.is_empty() {
                out.watched.insert(GRAND.to_owned(), grand_watched);
            }
            if grand_sent > 0 {
                out.sent.insert(GRAND.to_owned(), grand_sent);
            }
            // Non-grand owners use their own `units(ix, Some(owner))` projection so
            // count, hover list, and Tasks panel rows share identical membership.
            let mut owners = HashSet::new();
            for r in rows {
                if r.owner != GRAND && !r.owner.is_empty() && owners.insert(r.owner.as_str()) {
                    let scoped = input.units(ix, Some(r.owner.as_str()));
                    let (watched, sent) = Self::collect_watched(&scoped, rows, &r.owner);
                    if !watched.is_empty() {
                        out.watched.insert(r.owner.clone(), watched);
                    }
                    if sent > 0 {
                        out.sent.insert(r.owner.clone(), sent);
                    }
                }
            }
            let x = model::sections(&us, rows);
            for u in x.working.iter().chain(&x.open).chain(&x.finished) {
                for l in u.look.iter().chain(u.kids.iter()).flat_map(model::flat) {
                    let Some(pane) = l.pane.as_ref().filter(|_| l.opens()) else {
                        continue;
                    };
                    if rows[l.row].owner == GRAND && !out.own_panes.contains(pane) {
                        out.own_panes.push(pane.clone());
                    }
                }
            }
            out
        })
    }

    pub(super) fn sidebar_ledger(&self) {
        self.ledger.sig.set(self.ledger_sig());
    }

    pub(super) fn skipper_sent(&self, owner: &str) -> usize {
        self.ledger_with(|_, c| c.summed.sent.get(owner).copied().unwrap_or(0))
    }

    pub(super) fn ledger_work_title(&self, owner: &str) -> Option<String> {
        if !self.ledger.loaded {
            return None;
        }
        self.ledger_with(|_, c| c.summed.work_titles.get(owner).cloned())
    }

    /// The amber count on a Skipper's row: every row that needs the person
    /// for the Skiff agent, its own rows for a project or fleet Skipper.
    pub fn ledger_needs(&self, owner: Option<&str>) -> usize {
        if !self.ledger.loaded {
            return 0;
        }
        self.ledger_with(|_, c| match owner {
            None => c.summed.need,
            Some(o) => c.summed.owners.get(o).copied().unwrap_or(0),
        })
    }

    /// The Tasks tab's items for the scope the panel shows.
    fn ledger_view_of(&self, filter: Option<&str>) -> Rc<Projection> {
        self.ledger_with(|this, c| {
            let key = filter.map(str::to_owned);
            if let Some(p) = c.views.get(&key) {
                return p.clone();
            }
            let p = Rc::new(this.ledger_project(&c.rows, filter));
            c.views.insert(key, p.clone());
            p
        })
    }

    fn ledger_project(&self, rows: &[Row], filter: Option<&str>) -> Projection {
        self.ledger_input(rows, |input, ix| {
            let us = input.units(ix, filter);
            let x = model::sections(&us, rows);
            let mut items = Vec::new();
            if let Some(e) = &self.ledger.error {
                items.push(Item::Note(e.clone()));
            } else if x.working.is_empty() && x.open.is_empty() && x.finished.is_empty() {
                if let Some(f) = filter {
                    items.push(Item::Note(i18n::arg("ledger.noWorkIn", "name", &model::scope_name(f))));
                } else if self.ledger_scope().is_some() {
                    items.push(Item::Note(i18n::tr("ledger.noWorkHere").into()));
                }
            }
            for (label, part, fin) in [
                (i18n::tr("ledger.working"), &x.working, false),
                (i18n::tr("ledger.open"), &x.open, false),
                (i18n::tr("ledger.finished"), &x.finished, true),
            ] {
                if part.is_empty() {
                    continue;
                }
                items.push(Item::Sec(label));
                for u in part {
                    self.unit_lines(u, rows, ix, fin, &mut items);
                }
            }
            Projection {
                items,
                need: model::needing(&us),
                units: us.len(),
            }
        })
    }

    fn unit_lines(&self, u: &Unit, rows: &[Row], ix: &Index, fin: bool, out: &mut Vec<Item>) {
        if let Some(l) = &u.look {
            return self.task_lines(l, rows, ix, 0, fin, out);
        }
        // A plan row is a head for its tasks: its click opens its result.
        let r = &rows[u.row];
        let st = if fin { St::Done } else { u.st };
        let click = self
            .ledger
            .results
            .contains(&r.uid)
            .then(|| Target::Result(r.uid.clone()));
        out.push(Item::Line(self.line(
            r,
            ix,
            rows,
            st,
            String::new(),
            (click, None),
            None,
            (0, fin),
            progress(&u.kids),
        )));
        for k in &u.kids {
            self.task_lines(k, rows, ix, 1, fin, out);
        }
    }

    /// A task, or a hand-off with its tasks one step under it.
    fn task_lines(
        &self,
        l: &Look,
        rows: &[Row],
        ix: &Index,
        depth: u8,
        fin: bool,
        out: &mut Vec<Item>,
    ) {
        for (k, depth, count) in std::iter::once((l, depth, progress(&l.kids)))
            .chain(l.kids.iter().map(|k| (k, depth + 1, None)))
        {
            let r = &rows[k.row];
            let label =
                k.st.need()
                    .filter(|_| !fin)
                    .map_or_else(|| k.place.clone(), str::to_owned);
            let targets = model::task_targets(k, r, self.ledger.results.contains(&r.uid), fin);
            out.push(Item::Line(self.line(
                r,
                ix,
                rows,
                k.st,
                label,
                targets,
                k.pane.clone().filter(|_| k.opens()),
                (depth, fin),
                count,
            )));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn line(
        &self,
        r: &Row,
        ix: &Index,
        rows: &[Row],
        st: St,
        label: String,
        (click, icon): (Option<Target>, Option<Target>),
        pane: Option<String>,
        (depth, fin): (u8, bool),
        count: Option<String>,
    ) -> Line {
        let need = !fin && st.need().is_some();
        // Disk use removed the work folder: the row stays, and says so.
        let flushed = !need && !self.ledger.results.contains(&r.uid) && r.flushed_at.is_some();
        let parent_handoff = r
            .parent
            .as_deref()
            .and_then(|p| ix.by_uid.get(p))
            .is_some_and(|&p| rows[p].is_handoff());
        // The face of the Skipper a hand-off went to, or the project's
        // letters on a project Skipper's own row. A fleet Skipper's task
        // shows its project's letters.
        let has_face = |scope: &str| {
            model::scope_fleet(scope).is_some() || self.projects.iter().any(|p| p.name == scope)
        };
        let own_fleet = model::scope_fleet(&r.owner).is_some();
        let tagged = !r.is_handoff() && (own_fleet || r.owner != GRAND && !parent_handoff);
        let tag = tagged
            .then(|| if own_fleet { &r.project } else { &r.owner })
            .filter(|name| self.projects.iter().any(|p| &&p.name == name));
        let mark = if r.is_handoff() && has_face(&r.project) {
            Mark::Face(r.project.clone())
        } else if let Some(name) = tag {
            Mark::Tag(name.clone())
        } else {
            Mark::State(match st {
                _ if fin => "closed",
                _ if need => "needs",
                St::Sent => "working",
                St::Done => "done",
                _ => "none",
            })
        };
        Line {
            uid: r.uid.clone(),
            title: model::title_of(r),
            label: if flushed {
                i18n::tr("ledger.resultFlushed").into()
            } else {
                label
            },
            st,
            need,
            head: r.is_plan() || r.is_handoff(),
            depth,
            fin,
            count,
            pane,
            click,
            icon,
            mark,
        }
    }

    // ---- Where the panel shows ----

    /// The coordinator a session is: `grand`, a project or `fleet:<name>`.
    fn coordinator_of(&self, id: &str) -> Option<String> {
        let s = &self.screens[self.find(id)?].info;
        if s.coordinator && s.state != SessionState::Done {
            return Some(GRAND.to_owned());
        }
        Self::skipper_scope(s).map(str::to_owned)
    }

    /// The owner whose rows the panel shows: the Skipper of the view on screen.
    fn ledger_owner(&self) -> Option<String> {
        self.coordinator_of(self.ledger.view.as_deref()?)
    }

    /// The panel's scope: `None` for the Skiff agent, else the project or fleet.
    pub(crate) fn ledger_filter(&self) -> Option<String> {
        self.ledger_owner().filter(|o| o != GRAND)
    }

    /// A Skipper's view is on screen: Tasks and Schedules can show.
    fn tasks_ok(&self) -> bool {
        // A Host that went away keeps the panel with its last rows.
        let gone = self.hosts.down || self.connection.data.as_ref().is_none_or(|c| c.is_closed());
        let read = self.ledger.source.is_some() || (gone && self.ledger.loaded);
        self.ledger.view.is_some() && (!self.remote() || read)
    }

    /// A view can show: Tasks beside a Skipper's pane, Files and Changes
    /// beside any pane or project. A preview over the panes never hides the panel.
    fn ledger_wanted(&self) -> bool {
        self.tasks_ok() || self.tab_ok(Tab::Files)
    }

    /// The panel is on screen: maximize hides it.
    pub fn ledger_shown(&self) -> bool {
        self.ledger_wanted() && self.maximized.is_none() && self.settings.is_none()
    }

    /// Each frame: which Skipper's view is on screen, the split's child,
    /// and the keys.
    pub fn ledger_settle(&mut self, cx: &mut Context<Self>) {
        self.ledger_start(cx);
        // Mission control also needs Hosts whose sidebar sections are folded.
        if self.mission.open {
            for id in self.endpoints() {
                if id != self.hosts.shown
                    && let Some(route) = self.host_route(&id)
                {
                    self.with_host(route, |view| {
                        view.ledger_start(cx);
                        view.sidebar_ledger();
                    });
                }
            }
        }
        self.split_restore();
        // The one pane on screen: the focused session, or the one session of
        // a group whose other panes are empty.
        let on_screen = match self.shown_group() {
            None => self.active.clone(),
            Some(g) => {
                let mut real = g
                    .layout
                    .sessions()
                    .into_iter()
                    .filter(|s| !skiff_core::group::is_slot(s) && self.find(s).is_some());
                real.next().filter(|_| real.next().is_none())
            }
        };
        let grouped = self.group.is_some();
        let view = self.ledger.view.clone();
        self.ledger.view = match on_screen {
            // The split's child has the keys: the Skipper's view stays.
            Some(a)
                if !grouped
                    && view.as_ref().is_some_and(|sk| {
                        self.ledger.splits.get(sk).and_then(|sp| sp.child.as_ref()) == Some(&a)
                            && self.coordinator_of(sk).is_some()
                    }) =>
            {
                view.clone()
            }
            Some(a) if self.coordinator_of(&a).is_some() => Some(a),
            _ => None,
        };
        // The one Ledger follows the focused Skipper. Each Skipper keeps its own place in it.
        if self.ledger.view != view {
            if let Some(key) = view.as_deref().and_then(|sk| self.ledger_view_key(sk)) {
                let kept = (
                    self.ledger.want,
                    self.ledger.scroll.offset(),
                    self.ledger.list_scroll.as_ref().map(|s| s.offset()),
                    self.ledger.lit.clone(),
                );
                self.ledger.views.insert(key, kept);
            }
            let back = self
                .ledger
                .view
                .as_deref()
                .and_then(|sk| self.ledger_view_key(sk))
                .and_then(|key| self.ledger.views.get(&key).cloned());
            if let Some((tab, offset, list, lit)) = back {
                self.ledger.want = tab;
                self.ledger.tab = tab;
                self.ledger.scroll.set_offset(offset);
                if let (Some(scroll), Some(offset)) = (&self.ledger.list_scroll, list) {
                    scroll.set_offset(offset);
                }
                self.ledger.lit = lit;
            }
        }
        if let Some(sk) = self.ledger.view.clone() {
            // The Skipper comes on screen: its split is checked against its
            // children now. On screen, only a child that went gives its place.
            self.split_check(&sk, view.as_ref() != Some(&sk));
        }
        self.ledger
            .splits
            .retain(|sk, _| self.screens.iter().any(|s| s.info.id == *sk));
        if !self.peek_on() || self.peek.as_ref().map(|p| p.gen_id) != self.ledger.ours {
            self.ledger.preview = None;
            self.ledger.ours = None;
        }
        self.work_settle();
        self.work_land(cx);
        self.read_project_counts(cx);
        self.settle_tab();
        self.sync_worktree_field();
        let open = self.ledger_shown() && !self.ledger_railed();
        if open && self.ledger.tab == Tab::Schedules && !self.hosts.background {
            self.schedule_fields();
        }
        if self.keys == Keys::Ledger && !open {
            self.keys = Keys::Terminal;
        }
        if self.keys != Keys::Ledger {
            self.ledger.stop = None;
        }
        if !open {
            self.ledger.motion.borrow_mut().drawn = false;
        }
        if self.ledger.view != view || self.split_pair().is_none() || self.maximized.is_some() {
            self.close_child_list();
        }
        self.split_save();
        self.ledger.sig.set(self.ledger_sig());
    }

    // ---- The Skipper split ----

    /// The Skipper whose view can hold a split: its pane is the single view.
    fn split_skipper(&self) -> Option<String> {
        self.ledger.view.clone().filter(|_| self.group.is_none())
    }

    /// The Skipper and the child on screen.
    fn split_pair(&self) -> Option<(String, String)> {
        let sk = self.split_skipper()?;
        let child = self.ledger.splits.get(&sk)?.child.clone()?;
        (self.find(&child).is_some() && !self.peek_on()).then_some((sk, child))
    }

    /// The key of a Skipper's place in the Ledger: its Host and scope. A new
    /// session of the same Skipper keeps the place.
    fn ledger_view_key(&self, sk: &str) -> Option<String> {
        let s = &self.screens[self.find(sk)?].info;
        let scope = if s.coordinator { GRAND } else { Self::skipper_scope(s)? };
        Some(format!("{:?}|{scope}", self.hosts.shown))
    }

    /// The Skipper whose view is on screen, by session.
    pub fn ledger_view(&self) -> Option<&str> {
        self.ledger.view.as_deref()
    }

    /// The Skipper split's sessions, for the modes and the pane keys.
    pub fn ledger_split_ids(&self) -> Option<Vec<String>> {
        let (sk, child) = self.split_pair()?;
        let ids = self.ledger.splits.get(&sk)?.layout.sessions();
        Some(
            if ids.len() == 2 && ids.contains(&sk) && ids.contains(&child) {
                ids
            } else {
                vec![sk, child]
            },
        )
    }

    /// The Skipper split as a layout: its saved tree, with the divider where the person left it.
    pub fn ledger_split(&self) -> Option<Layout> {
        let (sk, child) = self.split_pair()?;
        let layout = &self.ledger.splits.get(&sk)?.layout;
        let ids = layout.sessions();
        Some(
            if ids.len() == 2 && ids.contains(&sk) && ids.contains(&child) {
                layout.clone()
            } else {
                pair(&sk, &child)
            },
        )
    }

    /// The child pane of the split on screen.
    pub fn ledger_split_child(&self) -> Option<String> {
        self.split_pair().map(|(_, child)| child)
    }

    /// The Skipper's saved tree with `child` in the last child's place: a
    /// resized split keeps its shape.
    fn child_in(&self, sk: &str, child: &str) -> Layout {
        let Some(sp) = self.ledger.splits.get(sk) else {
            return pair(sk, child);
        };
        match sp.layout.sessions().into_iter().find(|x| x != sk) {
            Some(old) => swapped(&sp.layout, &old, child),
            None => pair(sk, child),
        }
    }

    /// `restoreSplit` and `splitLoses`: the split keeps its child while that
    /// one is live, and with `strict` while it is still a child. Else the
    /// first child takes its place. With none, the split closes. A closed
    /// split stays closed.
    fn split_check(&mut self, sk: &str, strict: bool) {
        let Some(child) = self.ledger.splits.get(sk).and_then(|sp| sp.child.clone()) else {
            return;
        };
        let live = self.find(&child).is_some();
        // Before the first read, the Skiff agent's Ledger panes are not known.
        if live && !(strict && self.ledger.loaded) {
            return;
        }
        let list = self.split_children(sk);
        if live && list.contains(&child) {
            return;
        }
        let had_keys = self.active.as_deref() == Some(child.as_str());
        let next = list.into_iter().find(|x| *x != child);
        let layout = next.as_ref().map(|n| self.child_in(sk, n));
        if let Some(sp) = self.ledger.splits.get_mut(sk) {
            if let Some(layout) = layout {
                sp.layout = layout;
            }
            sp.child = next.clone();
        }
        // The keys were in the child that went: the next one takes them, else the Skipper.
        if had_keys && self.group.is_none() {
            let to = next.unwrap_or_else(|| sk.to_owned());
            self.select(&to);
            self.current = Some(format!("session:{to}"));
        }
    }

    /// A divider drag in the split: the split at `path` takes the pointer's
    /// place in its box as its ratio, kept in 0.1 to 0.9. False with no split on screen.
    pub fn ledger_drag_divider(
        &mut self,
        path: &str,
        at: Bounds<Pixels>,
        to: Point<Pixels>,
    ) -> bool {
        let Some((sk, _)) = self.split_pair() else {
            return false;
        };
        let Some(sp) = self.ledger.splits.get_mut(&sk) else {
            return false;
        };
        let mut node = &mut sp.layout;
        for step in path.chars() {
            let Layout::Split { a, b, .. } = node else {
                return true;
            };
            node = if step == 'a' { a } else { b };
        }
        if let Layout::Split { dir, ratio, .. } = node {
            let part = if *dir == SplitDir::Row {
                (to.x - at.origin.x) / at.size.width
            } else {
                (to.y - at.origin.y) / at.size.height
            };
            *ratio = part.clamp(0.1, 0.9).into();
        }
        true
    }

    /// The split on screen as text, for the next run. Empty with none.
    fn split_text(&self) -> String {
        let Some((sk, child)) = self.split_pair() else {
            return String::new();
        };
        let Some(layout) = self.ledger_split() else {
            return String::new();
        };
        serde_json::json!({
            "skipper": sk,
            "child": child,
            "layout": layout,
            "focus": self.active,
        })
        .to_string()
    }

    /// Keeps the split on screen for the next run. A divider drag saves at its end.
    fn split_save(&mut self) {
        if !self.ledger.restored || self.divider.is_some() || self.hosts.down {
            return;
        }
        self.ledger.saved = self.split_text();
    }

    /// The Skipper split of the last run comes back with its child and its
    /// divider, and the keys go to the pane that had them. It waits a moment
    /// for its Skipper's session.
    fn split_restore(&mut self) {
        if self.ledger.restored || self.hosts.down {
            return;
        }
        let late = self.ledger.born.elapsed() > Duration::from_secs(5);
        let saved: Option<serde_json::Value> = serde_json::from_str(&self.ledger.saved).ok();
        let Some(saved) = saved else {
            self.ledger.restored = true;
            return;
        };
        let word = |key: &str| saved.get(key).and_then(|v| v.as_str()).map(str::to_owned);
        let (Some(sk), Some(child)) = (word("skipper"), word("child")) else {
            self.ledger.restored = true;
            return;
        };
        if self.group.is_some() || self.active != word("focus") {
            self.ledger.restored = true;
            return;
        }
        if self.coordinator_of(&sk).is_none() {
            // Its Skipper is not here yet. After a moment, it is gone.
            self.ledger.restored = late;
            return;
        }
        self.ledger.restored = true;
        let layout = saved
            .get("layout")
            .and_then(|v| serde_json::from_value::<Layout>(v.clone()).ok())
            .map(|mut l| {
                l.clamp_ratios();
                l
            })
            .filter(|l| {
                let ids = l.sessions();
                ids.len() == 2 && ids.contains(&sk) && ids.contains(&child)
            })
            .unwrap_or_else(|| pair(&sk, &child));
        self.ledger.splits.insert(
            sk.clone(),
            Split {
                child: Some(child.clone()),
                layout,
            },
        );
        self.group = None;
        self.select(&sk);
        self.current = Some(format!("session:{sk}"));
        self.ledger.view = Some(sk.clone());
        self.split_check(&sk, true);
        let shown = self.ledger_split_child();
        if let Some(focus) = word("focus").filter(|f| shown.as_ref() == Some(f)) {
            self.select(&focus);
            self.current = Some(format!("session:{focus}"));
        }
    }

    /// The panel shows as its rail: it is folded.
    pub fn ledger_railed(&self) -> bool {
        self.ledger.folded
    }

    /// The open panel covers the right of the panes: the window has no
    /// room for the panel beside them.
    pub fn ledger_over(&self) -> bool {
        !self.ledger.folded && self.ledger.room.get() - PANES < LEAST
    }

    /// The room the panel takes from the panes.
    pub fn ledger_width(&self) -> f32 {
        match (self.ledger_shown(), self.ledger_railed() || self.ledger_over()) {
            (false, _) => 0.,
            (true, true) => RAIL,
            (true, false) => crate::edge::fit(
                self.ledger.width,
                LEAST,
                WIDTH,
                self.ledger.wide.get(),
                self.ledger.room.get() - PANES,
            ),
        }
    }

    /// The width the open panel draws, with its rail.
    pub fn ledger_panel_width(&self) -> f32 {
        if self.ledger_over() {
            LEAST.min(self.ledger.room.get())
        } else {
            self.ledger_width()
        }
    }

    /// The children of a Skipper. A project Skipper: every session of its
    /// project. A fleet Skipper: the same over its fleet's projects. The
    /// Skiff agent: the panes of its Ledger rows, then every shell. Never
    /// the Skipper's own pane or a Skipper of another scope.
    fn split_children(&self, sk: &str) -> Vec<String> {
        let Some(scope) = self.coordinator_of(sk) else {
            return Vec::new();
        };
        let mut order: Vec<&SessionInfo> = self.screens.iter().map(|s| &s.info).collect();
        order.sort_by_key(|s| s.started_at);
        let live = |s: &&SessionInfo| s.id != sk && s.state != SessionState::Done;
        if scope == GRAND {
            let mut out: Vec<String> = if self.ledger.loaded {
                self.ledger_with(|_, c| c.summed.own_panes.clone())
            } else {
                Vec::new()
            };
            out.retain(|id| id != sk);
            for s in order.into_iter().filter(live) {
                if s.role == Role::Shell && !s.coordinator && !out.contains(&s.id) {
                    out.push(s.id.clone());
                }
            }
            return out;
        }
        let fleet = model::scope_fleet(&scope);
        order
            .into_iter()
            .filter(live)
            .filter(|s| {
                let Some(pl) = self.session_place(s) else {
                    return false;
                };
                let p = &self.projects[pl.project];
                let inside = match fleet {
                    Some(f) => p.fleet.as_deref() == Some(f),
                    None => p.name == scope,
                };
                let own = match self.coordinator_of(&s.id) {
                    None => true,
                    Some(c) if c == scope => true,
                    Some(c) => {
                        fleet.is_some()
                            && self
                                .projects
                                .iter()
                                .any(|p| p.name == c && p.fleet.as_deref() == fleet)
                    }
                };
                inside && own
            })
            .map(|s| s.id.clone())
            .collect()
    }

    /// The children of the Skipper on screen.
    pub fn ledger_children(&self) -> Vec<String> {
        self.split_skipper()
            .map(|sk| self.split_children(&sk))
            .unwrap_or_default()
    }

    /// The Skipper whose view can hold a split, when `id` is its pane.
    pub fn ledger_is_split_skipper(&self, id: &str) -> bool {
        self.split_skipper().as_deref() == Some(id)
    }

    /// The newest Ledger task of a pane, else "".
    pub fn pane_task(&self, id: &str) -> String {
        self.ledger
            .rows
            .iter()
            .rev()
            .find(|r| !r.elsewhere && r.pane_id.as_deref() == Some(id))
            .map(model::title_of)
            .unwrap_or_default()
    }

    /// Shows `id` as the child of the Skipper on screen. `focus`: the child
    /// takes the keys and its row. Else the keys stay where they are, unless
    /// the child that leaves had them.
    pub fn show_child(&mut self, id: &str, focus: bool) {
        let Some(sk) = self.split_skipper() else {
            return;
        };
        if id == sk || self.find(id).is_none() {
            return;
        }
        let was = self.ledger_split_child();
        let layout = self.child_in(&sk, id);
        self.ledger.splits.insert(
            sk,
            Split {
                child: Some(id.to_owned()),
                layout,
            },
        );
        self.maximized = None;
        if focus || was.is_some() && self.active == was {
            self.select(id);
            self.current = Some(format!("session:{id}"));
            self.keys = Keys::Terminal;
        }
    }

    /// Closes the split. The child session keeps running. The Skipper's pane
    /// takes the keys if the child had them.
    fn close_split(&mut self) {
        let Some((sk, child)) = self.split_pair() else {
            return;
        };
        self.close_child_list();
        if let Some(sp) = self.ledger.splits.get_mut(&sk) {
            sp.child = None;
        }
        if self.active.as_ref() == Some(&child) {
            self.select(&sk);
            self.current = Some(format!("session:{sk}"));
            self.keys = Keys::Terminal;
        }
    }

    /// In the Skippers view, the Skipper that the pane `id` leads back to:
    /// the split's Skipper for its child, else the Skipper that owns `id`
    /// while that Skipper is off screen. Every path that shows a child in
    /// place of its Skipper gets the same answer. One level: never a chain.
    pub fn way_back(&self, id: &str) -> Option<String> {
        if !self.skippers_view {
            return None;
        }
        if let Some((sk, child)) = self.split_pair()
            && child == id
        {
            return Some(sk);
        }
        let sk = self.owning_skipper(id)?;
        (!self.shown_ids().contains(&sk)).then_some(sk)
    }

    /// The Skipper a child belongs to: the owner of the pane's newest Ledger
    /// row, else the project's Skipper, else the fleet's, as the Skipper's
    /// children list it, else the Skiff agent when its children list it.
    /// None for a Skipper's own pane.
    fn owning_skipper(&self, id: &str) -> Option<String> {
        if self.coordinator_of(id).is_some() {
            return None;
        }
        let owner = self
            .ledger
            .rows
            .iter()
            .rev()
            .find(|r| !r.elsewhere && r.pane_id.as_deref() == Some(id))
            .and_then(|r| self.target_session(&Target::Skipper(r.owner.clone())));
        if let Some(sk) = owner.filter(|sk| sk != id) {
            return Some(sk);
        }
        let s = &self.screens[self.find(id)?].info;
        let mut scopes = Vec::new();
        if let Some(pl) = self.session_place(s) {
            let p = &self.projects[pl.project];
            scopes.push(p.name.clone());
            if let Some(f) = &p.fleet {
                scopes.push(format!("fleet:{f}"));
            }
        }
        let skippers = scopes.iter().filter_map(|scope| self.skipper_of(scope));
        let admiral = self.admiral().into_iter();
        skippers
            .chain(admiral)
            .map(|i| self.screens[i].info.id.clone())
            .find(|sk| self.split_children(sk).iter().any(|c| c == id))
    }

    /// Back to the Skipper's pane: the split closes, or the Skipper shows
    /// again in place of the child. The Skipper's pane takes the keys.
    pub fn back_to_skipper(&mut self, sk: &str) {
        if self.find(sk).is_none() {
            return;
        }
        if self.split_pair().is_some_and(|(s, _)| s == sk) {
            self.close_split();
            self.select(sk);
        } else {
            self.show_session(sk);
        }
        self.current = Some(format!("session:{sk}"));
        self.keys = Keys::Terminal;
    }

    /// The pane's × and the close key: the child of the split closes the
    /// split. False for any other pane.
    pub fn ledger_close_pane(&mut self, id: &str) -> bool {
        if self.ledger_split_child().as_deref() != Some(id) {
            return false;
        }
        self.close_split();
        true
    }

    /// The split button: opens the split on the first child, or closes it.
    pub fn toggle_split(&mut self) {
        if self.split_pair().is_some() {
            return self.close_split();
        }
        if let Some(first) = self.ledger_children().into_iter().next() {
            self.show_child(&first, false);
        }
    }

    /// The Skiff agent's pane alone. Focus mode keeps the Ledger and
    /// maximize hides it, so the two stay two states, as with many panes.
    pub fn ledger_two_states(&self) -> bool {
        self.active
            .as_deref()
            .and_then(|a| self.find(a))
            .is_some_and(|i| {
                let s = &self.screens[i].info;
                s.coordinator && s.state != SessionState::Done
            })
    }

    /// The next or previous child, wrapping. With the split closed, the next
    /// key opens it on the first child and the previous key on the last.
    fn step_child(&mut self, next: bool) {
        let Some(sk) = self.split_skipper() else {
            return;
        };
        let list = self.split_children(&sk);
        if list.is_empty() {
            return;
        }
        let now = self.ledger_split_child();
        let at = now.as_ref().and_then(|n| list.iter().position(|x| x == n));
        let to = match (at, next) {
            (None, true) => 0,
            (None, false) => list.len() - 1,
            (Some(i), true) => (i + 1) % list.len(),
            (Some(i), false) => (i + list.len() - 1) % list.len(),
        };
        if Some(&list[to]) != now.as_ref() || self.active.as_ref() != Some(&list[to]) {
            let id = list[to].clone();
            self.show_child(&id, true);
        }
    }

    // ---- Actions ----

    /// Folds the panel to its rail, or opens it. Nothing while the panel is not on screen.
    pub fn toggle_ledger(&mut self) {
        if !self.ledger_shown() {
            return;
        }
        self.ledger.folded = !self.ledger.folded;
        store::set(FOLD_KEY, Some(if self.ledger.folded { "1" } else { "0" }));
        if self.ledger.folded && self.keys == Keys::Ledger {
            self.keys = Keys::Terminal;
        }
    }

    fn set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if !self.tab_ok(tab) {
            return;
        }
        if self.ledger.want != tab {
            self.ledger.want = tab;
            self.store_tab(tab);
        }
        if self.ledger.tab == tab {
            return;
        }
        self.ledger.tab = tab;
        self.ledger.lit = None;
        // A preview that a row of another view opened ends.
        if self.peek.as_ref().is_some_and(|p| is_work_key(&p.key)) {
            self.end_preview();
        }
        if tab.work() {
            return;
        }
        // Refresh the next run time when switching tabs.
        self.ledger.stamp.clear();
        self.ledger_poll(cx);
    }

    /// A workspace switch starts with that workspace's work.
    pub(crate) fn reset_workspace_scope(&mut self) {
        self.ledger.all_work = false;
    }

    fn toggle_all_work(&mut self) {
        self.ledger.all_work = !self.ledger.all_work;
        store::set(ALL_KEY, Some(if self.ledger.all_work { "1" } else { "0" }));
    }

    /// The session a target opens now, when it has one.
    fn target_session(&self, t: &Target) -> Option<String> {
        match t {
            Target::Pane(id) => self.find(id).map(|_| id.clone()),
            Target::Skipper(owner) => {
                let i = if owner == GRAND {
                    self.admiral()
                } else {
                    self.skipper_of(owner)
                };
                i.map(|i| self.screens[i].info.id.clone())
            }
            Target::Result(_) => None,
        }
    }

    /// Shows `id` alone and gives it the keys. In the Skippers view, its head
    /// leads back to the Skipper that owns it.
    fn show_in_place(&mut self, id: &str) {
        self.show_session(id);
        self.keys = Keys::Terminal;
    }

    /// A row's click or icon: a live pane shows in the Skipper split, so the
    /// Skipper's view stays. Only a local result uses Settings › Open with.
    fn ledger_open(&mut self, t: Target, cx: &mut Context<Self>) {
        if self.hosts.down || (self.remote() && !self.connection.same_data(&self.ledger.source)) {
            return;
        }
        match &t {
            Target::Pane(id) => {
                let split = self
                    .split_skipper()
                    .is_some_and(|sk| sk != *id && self.find(id).is_some());
                if split {
                    self.show_child(id, true);
                } else if self.find(id).is_some() {
                    self.show_in_place(id);
                }
            }
            Target::Skipper(_) => {
                if let Some(id) = self.target_session(&t) {
                    self.show_in_place(&id);
                }
            }
            Target::Result(uid) => {
                if self.remote() {
                    return self.open_remote_result(uid, cx);
                }
                let uid = uid.clone();
                self.bg(
                    cx,
                    move || {
                        let file = ledger::path().map_err(|e| format!("{e:#}"))?;
                        ledger::result_here(&file, &uid, dirs::home_dir().as_deref())
                            .map_err(|e| format!("{e:#}"))
                    },
                    |this, path: Result<std::path::PathBuf, String>, cx| match path {
                        Ok(path) => {
                            this.open_path(path, cx);
                            this.ledger.ours = Some(this.peek_gen);
                        }
                        Err(e) => this.error = Some(e),
                    },
                );
            }
        }
    }

    // ---- Keys ----

    /// The keys of the rows on screen, in order.
    fn ledger_keys(&self) -> Vec<String> {
        if self.ledger.tab == Tab::Schedules {
            if self.ledger.editor.page().is_some() {
                return self.series_lines().into_iter().map(|l| l.uid).collect();
            }
            return self
                .shown_schedules()
                .iter()
                .map(|s| format!("sc:{}", s.schedule.uid))
                .collect();
        }
        let view = self.ledger_view_of(self.ledger_filter().as_deref());
        view.items
            .iter()
            .filter_map(|i| match i {
                Item::Line(l) => Some(l.uid.clone()),
                _ => None,
            })
            .collect()
    }

    /// The row with the keys: the lit one, else the first that needs the
    /// person, else the first.
    fn ledger_lit(&self) -> Option<String> {
        let keys = self.ledger_keys();
        if let Some(l) = self.ledger.lit.as_ref().filter(|l| keys.contains(l)) {
            return Some(l.clone());
        }
        if self.ledger.tab == Tab::Tasks {
            let view = self.ledger_view_of(self.ledger_filter().as_deref());
            let need = view.items.iter().find_map(|i| match i {
                Item::Line(l) if l.need => Some(l.uid.clone()),
                _ => None,
            });
            if need.is_some() {
                return need;
            }
        }
        keys.into_iter().next()
    }

    /// The lit row comes into sight.
    fn ledger_reveal(&self) {
        if let Some(lit) = &self.ledger.lit {
            self.reveal_row(lit);
        }
    }

    /// Reveals the matching watched Tasks for `(host, scope)` in the Ledger
    /// panel, unfolding the panel and switching to Tasks while preserving
    /// keyboard focus. Plans in GPUI are always expanded.
    pub(crate) fn reveal_watched_tasks(
        &mut self,
        host: Option<String>,
        scope: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if host != self.hosts.shown {
            let Some(route) = self.host_route(&host) else {
                return;
            };
            if !self.focus_route(route) || self.hosts.shown != host {
                return;
            }
        }
        self.hosts.folded.remove(&self.hosts.shown);
        let session = match &scope {
            Some(sc) => self.skipper_of(sc),
            None => self.admiral(),
        }
        .map(|i| self.screens[i].info.id.clone());
        let Some(id) = session else {
            return;
        };
        let prev_keys = self.keys.clone();
        self.tree_selection = Default::default();
        self.maximized = None;
        if self.peek_on() && self.peek.as_ref().map(|p| p.gen_id) != self.ledger.ours {
            self.close_preview();
        }
        self.show_session(&id);
        // Save the previous scope before switching the new Ledger to Tasks.
        self.ledger_settle(cx);
        self.keys = prev_keys;
        if self.ledger.folded {
            self.ledger.folded = false;
            store::set(FOLD_KEY, Some("0"));
        }
        self.set_tab(Tab::Tasks, cx);
        let owner = scope.as_deref().unwrap_or(GRAND);
        if let Some(first) = self.watched_tasks(owner).into_iter().next() {
            self.reveal_row(&first.uid);
            let seq = self.ledger.flash.as_ref().map_or(0, |f| f.1) + 1;
            self.ledger.flash = Some((first.uid, seq, Instant::now()));
        }
    }

    /// The row of `lit` comes into sight.
    fn reveal_row(&self, lit: &str) {
        let at = if self.ledger.tab == Tab::Schedules {
            if self.ledger.editor.page().is_some() {
                self.ledger_keys()
                    .iter()
                    .position(|k| k == lit)
                    .map(|i| i + 2)
            } else {
                // A head with no row of its own is a line of the list too.
                self.schedule_lines().iter().position(|line| match line {
                    Sched::Row(s) => {
                        lit.strip_prefix("sc:") == Some(s.schedule.uid.as_str())
                    }
                    Sched::Head(..) => false,
                })
            }
        } else {
            let view = self.ledger_view_of(self.ledger_filter().as_deref());
            view.items
                .iter()
                .position(|i| matches!(i, Item::Line(l) if l.uid == lit))
        };
        if let Some(at) = at {
            self.ledger.scroll.scroll_to_item(at);
        }
    }

    fn ledger_step(&mut self, up: bool) {
        let keys = self.ledger_keys();
        if keys.is_empty() {
            return;
        }
        self.ledger.stop = None;
        let at = self
            .ledger
            .lit
            .as_ref()
            .and_then(|l| keys.iter().position(|k| k == l));
        let to = match (at, up) {
            (None, _) => 0,
            (Some(i), true) => (i + keys.len() - 1) % keys.len(),
            (Some(i), false) => (i + 1) % keys.len(),
        };
        self.ledger.lit = Some(keys[to].clone());
        self.ledger_reveal();
    }

    /// The keys go to the panel. A folded panel opens first.
    pub(crate) fn ledger_enter(&mut self) {
        if self.ledger.folded {
            self.toggle_ledger();
        }
        self.keys = Keys::Ledger;
        self.kbd = true;
        self.ledger.stop = None;
        if self.ledger.tab.work() {
            self.work_first();
        } else {
            self.ledger.lit = self.ledger_lit();
            self.ledger_reveal();
        }
        // With no row, the keys go to the rail.
        let row = if self.ledger.tab.work() {
            self.ledger.work.lit.is_some()
        } else {
            self.ledger.lit.is_some()
        };
        if !row {
            self.ledger.stop = Some(self.ledger.tab.stop());
        }
    }

    /// The keys go back to the pane they came from, else to the Skipper's
    /// pane. A preview that a row of the panel opened ends: the pane shows.
    /// Another preview over the panes takes the keys.
    pub(crate) fn ledger_leave(&mut self) {
        self.keys = Keys::Terminal;
        self.ledger.stop = None;
        if self.peek.as_ref().is_some_and(|p| is_work_key(&p.key)) {
            self.end_preview();
            self.keys = Keys::Terminal;
        }
        let shown = self
            .active
            .as_ref()
            .is_some_and(|a| self.shown_ids().contains(a));
        if !shown && let Some(sk) = self.ledger.view.clone() {
            self.select(&sk);
        }
        if self.peek_on() {
            self.keys = Keys::Peek;
        } else if self.active_index().is_none() {
            self.keys = Keys::Tree;
        }
    }

    /// The head's controls that Tab stops at, in their order on screen: the
    /// rail, then the worktree picker and Refresh, or the scope, Needs you and
    /// "+". The chevron and the rail's count take a click only.
    fn ledger_stops(&self) -> Vec<Stop> {
        // The rail is one stop: its focused view, else the view on screen.
        let strip = self
            .ledger
            .stop
            .filter(|s| Tab::of_stop(*s).is_some())
            .unwrap_or(self.ledger.tab.stop());
        let mut out = vec![strip];
        let target = self.ledger.work.target.as_ref();
        if self.ledger.tab.work() && target.is_some_and(|w| w.picker) {
            out.push(Stop::Field(K_WORKTREE));
        }
        if self.ledger.tab.work() && target.is_some() {
            out.push(Stop::Refresh);
        }
        if !self.ledger.tab.work() {
            if self.workspace.is_some() {
                out.push(Stop::Scope);
            }
            if self.ledger_view_of(self.ledger_filter().as_deref()).need > 0 {
                out.push(Stop::Need);
            }
        }
        if self.ledger.tab == Tab::Schedules {
            out.push(Stop::Add);
            if self.ledger.editor.page().is_some() {
                if !self.ledger.editor.making() {
                    out.push(Stop::Back);
                }
                out.extend(self.ledger.editor.stops());
            }
        }
        out
    }

    /// Tab and Shift+Tab: the head's controls, then the lit row. They stay in the panel.
    fn ledger_tab(&mut self, back: bool) {
        let stops = self.ledger_stops();
        // The lit row is the last stop.
        let rows = if self.ledger.tab.work() {
            !self.ledger.work.rows.borrow().is_empty()
        } else {
            self.ledger.editor.page().is_none() || !self.ledger_keys().is_empty()
        };
        let n = stops.len() + usize::from(rows);
        let at = match self.ledger.stop {
            Some(s) => stops.iter().position(|x| *x == s).unwrap_or(0),
            None if n == stops.len() => {
                if back {
                    0
                } else {
                    n - 1
                }
            }
            None => stops.len(),
        };
        let to = if back { (at + n - 1) % n } else { (at + 1) % n };
        self.ledger.stop = stops.get(to).copied();
        if let Some(stop) = self.ledger.stop {
            self.ledger.editor.reveal_control(stop, &self.ledger.scroll);
        }
        if let Some(Stop::Field(field)) = self.ledger.stop {
            self.input_focus = Some(field.to_owned());
            self.input_tabbed = true;
        }
        if self.ledger.stop.is_none() {
            if self.ledger.tab.work() {
                return self.work_first();
            }
            self.ledger.lit = self.ledger_lit();
            self.ledger_reveal();
        }
    }

    pub(crate) fn series_tab_from(&mut self, name: &str, back: bool) {
        self.keys = Keys::Ledger;
        self.ledger.stop = self
            .ledger_stops()
            .into_iter()
            .find(|s| matches!(s, Stop::Field(id) if *id == name));
        self.ledger_tab(back);
    }

    /// A press on a control of the head.
    fn ledger_press(&mut self, stop: Stop, window: &mut Window, cx: &mut Context<Self>) {
        match stop {
            Stop::Tasks | Stop::Schedules | Stop::Changes | Stop::Files => {
                // A pointer press enters the same order as a keyboard press.
                self.input_blur(window, cx);
                self.keys = Keys::Ledger;
                window.focus(&self.focus, cx);
                if self.ledger.folded {
                    self.toggle_ledger();
                    self.keys = Keys::Ledger;
                }
                if let Some(tab) = Tab::of_stop(stop) {
                    self.set_tab(tab, cx);
                    self.settle_tab();
                }
                self.ledger.stop = Some(self.ledger.tab.stop());
            }
            Stop::Refresh => {
                self.input_blur(window, cx);
                window.focus(&self.focus, cx);
                self.work_press(stop, cx);
            }
            Stop::Scope => self.toggle_all_work(),
            Stop::Need => {
                // The first row that needs the person comes into sight and
                // flashes. The rail's count opens the panel first.
                if self.ledger.folded {
                    self.toggle_ledger();
                }
                if self.ledger.tab != Tab::Tasks {
                    self.set_tab(Tab::Tasks, cx);
                    self.settle_tab();
                    if self.ledger.tab != Tab::Tasks {
                        return;
                    }
                }
                let view = self.ledger_view_of(self.ledger_filter().as_deref());
                let first = view.items.iter().find_map(|i| match i {
                    Item::Line(l) if l.need => Some(l.uid.clone()),
                    _ => None,
                });
                if let Some(uid) = first {
                    self.reveal_row(&uid);
                    let seq = self.ledger.flash.as_ref().map_or(0, |f| f.1) + 1;
                    self.ledger.flash = Some((uid, seq, Instant::now()));
                }
            }
            Stop::Add => self.show_series(None, cx),
            Stop::Back => self.leave_series(),
            Stop::More => self.series_menu_key(window),
            Stop::Field(field) => self.input_focus = Some(field.to_owned()),
            Stop::Control(_) => {} // Kit activates the focused editor control on key release.
        }
    }

    /// Enter uses the same target as a click.
    fn ledger_open_lit(&mut self, cx: &mut Context<Self>) {
        // A page opens with no run highlighted. Only Enter on a run opens its result.
        if self.ledger.tab == Tab::Schedules
            && self.ledger.editor.page().is_some()
            && self.ledger.lit.is_none()
        {
            return;
        }
        let Some(lit) = self.ledger_lit() else { return };
        if self.ledger.tab == Tab::Schedules {
            if let Some(uid) = lit.strip_prefix("sc:") {
                self.show_series(Some(uid.to_owned()), cx);
            } else {
                self.open_run_in_tasks(&lit, cx);
            }
            return;
        }
        let view = self.ledger_view_of(self.ledger_filter().as_deref());
        let click = view.items.iter().find_map(|i| match i {
            Item::Line(l) if l.uid == lit => l.click.clone(),
            _ => None,
        });
        if let Some(t) = click {
            self.ledger_open(t, cx);
        }
    }

    /// A plain key while the panel has the keys: the arrows step, Enter
    /// does the row's click, Tab goes to the controls, Esc leaves.
    pub fn ledger_key(
        &mut self,
        key: &str,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // On the rail, the arrows, Home and End move among the views. Enter
        // and Space show the view.
        if let Some(on) = self.ledger.stop.and_then(Tab::of_stop)
            && !shift
            && matches!(key, "up" | "down" | "home" | "end")
        {
            let tabs = self.rail_tabs();
            if let Some(at) = tabs.iter().position(|t| *t == on).or(Some(0))
                && !tabs.is_empty()
            {
                let n = tabs.len();
                let to = match key {
                    "up" => (at + n - 1) % n,
                    "down" => (at + 1) % n,
                    "home" => 0,
                    _ => n - 1,
                };
                self.ledger.stop = Some(tabs[to].stop());
            }
            return true;
        }
        if self.ledger.tab.work() && key != "tab" {
            if self.ledger.stop.is_some() && !shift && matches!(key, "enter" | "space") {
                if let Some(stop) = self.ledger.stop {
                    self.ledger_press(stop, window, cx);
                }
                return true;
            }
            if self.ledger.stop.is_some() && !shift && matches!(key, "up" | "down") {
                self.ledger.stop = None;
                self.work_first();
                return true;
            }
            return self.work_key(key, shift, cx);
        }
        match key {
            "menu" | "contextmenu" if self.ledger.tab == Tab::Schedules => {
                self.series_menu_key(window)
            }
            "f10" if shift && self.ledger.tab == Tab::Schedules => self.series_menu_key(window),
            "tab" => self.ledger_tab(shift),
            "left" | "escape"
                if !shift
                    && self.ledger.tab == Tab::Schedules
                    && self.ledger.editor.page().is_some() =>
            {
                self.leave_series()
            }
            _ if shift => return false,
            "down" | "up" => self.ledger_step(key == "up"),
            "enter" | "space" if self.ledger.stop.is_some() => {
                if let Some(stop) = self.ledger.stop {
                    self.ledger_press(stop, window, cx);
                }
            }
            "enter" => self.ledger_open_lit(cx),
            "escape" => self.ledger_leave(),
            _ => {}
        }
        true
    }

    /// An app key that the Ledger takes: its own key, the child keys, and
    /// the list keys while it has the keys. False: the key keeps its meaning.
    pub fn ledger_app_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match key {
            "ledger" => {
                self.toggle_ledger();
                return true;
            }
            "pagedown" | "pageup" => {
                self.step_child(key == "pagedown");
                return true;
            }
            _ => {}
        }
        if !self.ledger_shown() {
            return false;
        }
        // Ctrl+Shift+Up and Down: the previous or next view of the rail.
        if self.keys == Keys::Ledger && matches!(key, "down" | "up") {
            self.ledger_step_view(key == "up", cx);
            return true;
        }
        if self.keys == Keys::Ledger && self.ledger.tab.work() {
            match key {
                "enter" => {
                    self.ledger.stop = None;
                    let _ = self.work_key(key, false, cx);
                }
                _ => return false,
            }
            return true;
        }
        if self.keys == Keys::Ledger {
            match key {
                "m" if self.ledger.tab == Tab::Schedules => self.series_menu_key(window),
                // Ctrl+Shift+Enter opens the lit row, as Enter does. No pane to maximize from here.
                "enter" => self.ledger_open_lit(cx),
                _ => return false,
            }
            return true;
        }
        // Close pane in the split's child closes the split.
        key == "w"
            && !self.peek_on()
            && self.active.clone().is_some_and(|active| self.ledger_close_pane(&active))
    }

    /// The view before or after the one on screen, in rail order, round. On
    /// the rail the keys stay on the rail; else they go to the new view.
    fn ledger_step_view(&mut self, up: bool, cx: &mut Context<Self>) {
        let tabs = self.rail_tabs();
        let Some(to) = step_view(&tabs, self.ledger.tab, up) else {
            return;
        };
        let rail = self.ledger.stop.and_then(Tab::of_stop).is_some();
        // A Changes or Files view lights its own first row, not the old view's.
        self.ledger.work.lit = None;
        self.ledger.work.drawn.set(None);
        self.open_work(to, cx);
        if rail {
            self.ledger.stop = Some(self.ledger.tab.stop());
        } else if self.ledger.tab.work() {
            self.ledger.stop = None;
            self.ledger.work.land = true;
            self.work_land(cx);
        }
    }

    /// Every schedule of the Host, whatever pane has the focus, grouped by
    /// owner. Inside a group by next run; the groups by their soonest next run.
    fn shown_schedules(&self) -> Vec<&Summary> {
        use crate::settings::schedules::list::next_key;
        let mut list: Vec<(String, &Summary)> = self
            .ledger
            .editor
            .list
            .iter()
            .map(|s| (self.schedule_lane(Self::schedule_owner(s)).0, s))
            .collect();
        let mut soonest: HashMap<&str, (u8, String)> = HashMap::new();
        for (_, s) in &list {
            let key = next_key(s);
            soonest
                .entry(Self::schedule_owner(s))
                .and_modify(|k| {
                    if key < *k {
                        *k = key.clone();
                    }
                })
                .or_insert(key);
        }
        list.sort_by(|a, b| {
            let (oa, ob) = (Self::schedule_owner(a.1), Self::schedule_owner(b.1));
            soonest[oa]
                .cmp(&soonest[ob])
                .then_with(|| Self::lane_order((oa, &a.0), (ob, &b.0)))
                .then_with(|| next_key(a.1).cmp(&next_key(b.1)))
                .then_with(|| {
                    let name = |s: &Summary| s.schedule.name.to_lowercase();
                    name(a.1).cmp(&name(b.1))
                })
        });
        list.into_iter().map(|(_, s)| s).collect()
    }

    /// The lines of the Schedules tab, top to bottom: each owner's header,
    /// then its schedules.
    fn schedule_lines(&self) -> Vec<Sched<'_>> {
        let list = self.shown_schedules();
        let mut out = Vec::new();
        let mut at = 0;
        while at < list.len() {
            let owner = Self::schedule_owner(list[at]);
            let count = list[at..]
                .iter()
                .take_while(|s| Self::schedule_owner(s) == owner)
                .count();
            out.push(Sched::Head(owner, count));
            out.extend(list[at..at + count].iter().map(|s| Sched::Row(s)));
            at += count;
        }
        out
    }
}

impl Workspace {
    pub(crate) fn move_split(&mut self, skipper: &str, layout: Layout, focus: &str) {
        if let Some(sp) = self.ledger.splits.get_mut(skipper) {
            sp.layout = layout;
            self.select(focus);
            self.split_save();
        }
    }
}

#[cfg(test)]
mod watch_tests {
    use super::{WatchedTask, active_watch, watch_label};
    use crate::{i18n, screen::Screen, side::watcher_error};
    use gpui::{ScrollDelta, ScrollEvent, point};
    use skiff_core::session::SessionState;

    #[test]
    fn idle_skipper_keeps_held_tasks_and_scrolls_without_cursor_keys() {
        let mut screen = Screen::new(serde_json::from_value(serde_json::json!({
            "id": "s", "label": "s", "role": "task", "cwd": "/", "command": "test",
            "args": [], "state": "idle", "cols": 80, "rows": 24, "started_at": 1,
            "skipper": "project",
            "watch": {"since": 1, "pids": [1], "follows": ["p"],
                      "failure": {"kind": "held", "message": "draft", "at": 2}}
        })).unwrap());
        let tasks = [WatchedTask { title: "Task".into(), uid: "x".into() }];
        assert!(active_watch(&screen.info));
        let (word, tip) = watch_label(&screen.info, &tasks).unwrap();
        assert!(word.starts_with(&i18n::watching_count(1)));
        assert!(tip.contains("draft") && tip.contains("Task"));
        let watch = screen.info.watch.as_mut().unwrap();
        assert!(!watcher_error(watch));
        watch.failure.as_mut().unwrap().kind = "ledger".into();
        assert!(watcher_error(watch));
        assert!(!active_watch(&screen.info));

        screen.feed(b"\x1b[?1049h\x1b[?1007h", None);
        let wheel = ScrollEvent {
            delta: ScrollDelta::Lines(point(0., 3.)),
            ..Default::default()
        };
        assert_eq!(screen.scroll(&wheel, false), None);
        screen.info.skipper = None;
        screen.info.watch = None;
        assert_eq!(screen.scroll(&wheel, false).as_deref(), Some(&b"\x1b[A"[..]));
        screen.info.coordinator = true;
        assert_eq!(screen.scroll(&wheel, false), None);
        screen.info.state = SessionState::Working;
        assert_eq!(screen.scroll(&wheel, false).as_deref(), Some(&b"\x1b[A"[..]));
        screen.info.state = SessionState::Idle;
        screen.feed(b"\x1b[?1000h\x1b[?1006h", None);
        assert!(screen.scroll(&wheel, false).unwrap().starts_with(b"\x1b[<64;"));
    }
}

/// The view before or after `on` among the views of the rail, round. None
/// when no other view can show.
fn step_view(tabs: &[Tab], on: Tab, up: bool) -> Option<Tab> {
    let n = tabs.len();
    let at = tabs.iter().position(|t| *t == on)?;
    (n > 1).then(|| tabs[if up { (at + n - 1) % n } else { (at + 1) % n }])
}
