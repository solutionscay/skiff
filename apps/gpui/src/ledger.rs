//! The Ledger: Skipper's tasks, in a panel at the right of its pane, as
//! `workspace/ledger.ts` of the desktop app has it. It shows while a
//! Skipper's pane is the one pane on screen, or the left pane of its Skipper
//! split. Maximize hides it.
//!
//! Three sections, each shown when it has work: Working, Open and Finished.
//! A plan is a head row with its tasks under it. A row that needs the person
//! turns amber. A click on a row opens its pane or its result. The panel
//! never writes a task: it reads `ledger.db` read-only, again on each change.
//!
//! The Skipper split (`workspace/skipperSplit.ts`): the Skipper's pane at
//! the left and one child pane at the right. It is a view: no group is made.
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    hash::{Hash, Hasher},
    path::Path,
    rc::Rc,
};

use gpui::{Context, ScrollHandle, Window};
use skiff_client::{
    ledger::{self, Row},
    schedule::{self, Summary},
};
use skiff_core::{
    group::{Layout, SplitDir},
    session::{Role, SessionInfo, SessionState},
};

use self::model::{Index, Input, Look, St, Target, Unit};
use crate::{Keys, Workspace, store};

mod model;
mod panel;

/// The panel's width, and the width of its rail when folded.
pub const WIDTH: f32 = 360.;
pub const RAIL: f32 = 28.;

const FOLD_KEY: &str = "skiff.ledgerFolded";
const TAB_KEY: &str = "skiff.ledgerTab";
const ALL_KEY: &str = "skiff.ledgerAllWork";

/// The owner of the Skiff agent's rows.
const GRAND: &str = ledger::GRAND;

/// The tab on screen.
#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Tasks,
    Schedules,
}

/// A control of the head that Tab gives the keys to.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stop {
    Tasks,
    Schedules,
    Scope,
    Need,
    Add,
    Fold,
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

/// The counts of the rows, for the tree and the commands.
#[derive(Default)]
struct Summed {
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
    /// The rows whose result this computer can show.
    results: HashSet<String>,
    error: Option<String>,
    loaded: bool,
    generation: u64,
    /// What the last read saw: the file's stamp and the tab.
    stamp: String,
    reading: bool,
    started: bool,
    schedules: Vec<Summary>,
    schedule_error: Option<String>,
    pub folded: bool,
    /// The open workspace does not filter the rows.
    all_work: bool,
    tab: Tab,
    /// The lit row's key: a row's uid, or `sc:<uid>` for a schedule.
    lit: Option<String>,
    /// The head control with the keys.
    stop: Option<Stop>,
    /// The Skipper whose view is on screen, by session.
    view: Option<String>,
    /// Each Skipper's child pane in its split.
    child: HashMap<String, String>,
    /// The preview a row opened: the panel stays beside it.
    ours: Option<u64>,
    scroll: ScrollHandle,
    sig: Cell<u64>,
    cache: RefCell<Option<Cached>>,
}

impl Ledger {
    pub fn new() -> Self {
        Self {
            rows: Vec::new(),
            results: HashSet::new(),
            error: None,
            loaded: false,
            generation: 0,
            stamp: String::new(),
            reading: false,
            started: false,
            schedules: Vec::new(),
            schedule_error: None,
            folded: store::get(FOLD_KEY).as_deref() == Some("1"),
            all_work: store::get(ALL_KEY).as_deref() == Some("1"),
            tab: if store::get(TAB_KEY).as_deref() == Some("schedules") {
                Tab::Schedules
            } else {
                Tab::Tasks
            },
            lit: None,
            stop: None,
            view: None,
            child: HashMap::new(),
            ours: None,
            scroll: ScrollHandle::new(),
            sig: Cell::new(0),
            cache: RefCell::new(None),
        }
    }
}

/// Reads the ledger when its file changed since `old`. `None`: no change.
fn read(old: &str, schedules: bool, all: &[SessionInfo]) -> Option<Read> {
    let fail = |e: anyhow::Error| format!("{e:#}");
    let tab = if schedules { "s" } else { "t" };
    let failed = |message: String| {
        let stamp = format!("error:{message}|{tab}");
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
        format!("{}|{tab}", ledger::stamp(&file))
    } else {
        format!("none|{tab}")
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
    let results = rows
        .iter()
        .filter(|r| {
            r.result_path
                .as_deref()
                .is_some_and(|p| ledger::result_file(&file, p, home.as_deref()).is_ok())
        })
        .map(|r| r.uid.clone())
        .collect();
    let schedules = schedules.then(|| read_schedules(&file, all));
    Some(Read {
        stamp,
        rows,
        results,
        error: None,
        schedules,
    })
}

/// Every schedule, as Settings › Schedules reads them.
fn read_schedules(file: &Path, all: &[SessionInfo]) -> Result<Vec<Summary>, String> {
    if !file.exists() {
        return Ok(Vec::new());
    }
    let fail = |e: anyhow::Error| format!("{e:#}");
    let db = ledger::open_read(file).map_err(fail)?;
    let dir = file
        .parent()
        .ok_or_else(|| "the ledger has no folder".to_owned())?;
    schedule::summaries(&db, dir, Some(all), 0).map_err(fail)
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
    fn ledger_start(&mut self, cx: &mut Context<Self>) {
        if self.ledger.started {
            return;
        }
        self.ledger.started = true;
        cx.spawn(async move |this, cx| {
            loop {
                if this.update(cx, |view, cx| view.ledger_poll(cx)).is_err() {
                    break;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(2))
                    .await;
            }
        })
        .detach();
    }

    fn ledger_poll(&mut self, cx: &mut Context<Self>) {
        if self.ledger.reading {
            return;
        }
        self.ledger.reading = true;
        let old = self.ledger.stamp.clone();
        let schedules = self.ledger.tab == Tab::Schedules;
        let all: Vec<SessionInfo> = if schedules {
            self.screens.iter().map(|s| s.info.clone()).collect()
        } else {
            Vec::new()
        };
        self.bg(
            cx,
            move || read(&old, schedules, &all),
            |this, got, _| {
                let l = &mut this.ledger;
                l.reading = false;
                let Some(got) = got else { return };
                l.stamp = got.stamp;
                l.rows = got.rows;
                l.results = got.results;
                l.error = got.error;
                l.loaded = true;
                l.generation += 1;
                match got.schedules {
                    Some(Ok(list)) => {
                        l.schedules = list;
                        l.schedule_error = None;
                    }
                    Some(Err(e)) => l.schedule_error = Some(e),
                    None => {}
                }
            },
        );
    }

    /// The name of a session's pane, as `taskTitle` gives it.
    fn task_title(&self, s: &SessionInfo) -> String {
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
            let all: Vec<SessionInfo> = self.screens.iter().map(|s| s.info.clone()).collect();
            let mut rows = self.ledger.rows.clone();
            ledger::mark_live(Path::new(&self.socket), Some(&all), &mut rows);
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

    /// One count pass over every row of the view, whatever its owner.
    fn ledger_sum(&self, rows: &[Row]) -> Summed {
        self.ledger_input(rows, |input, ix| {
            let us = input.units(ix, None);
            let mut out = Summed::default();
            for l in model::open_looks(&us) {
                if l.st.need().is_some() {
                    out.need += 1;
                    *out.owners.entry(rows[l.row].owner.clone()).or_default() += 1;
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
                    items.push(Item::Note(format!("No work in {}.", model::scope_name(f))));
                } else if self.ledger_scope().is_some() {
                    items.push(Item::Note("No work in this workspace.".into()));
                }
            }
            for (label, part, fin) in [
                ("Working", &x.working, false),
                ("Open", &x.open, false),
                ("Finished", &x.finished, true),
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
                "Result flushed".into()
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
    fn ledger_filter(&self) -> Option<String> {
        self.ledger_owner().filter(|o| o != GRAND)
    }

    /// A Skipper's view is on screen. A preview a row opened keeps the
    /// panel; any other preview hides it.
    fn ledger_wanted(&self) -> bool {
        let foreign = self.peek_on() && self.peek.as_ref().map(|p| p.gen_id) != self.ledger.ours;
        self.ledger.view.is_some() && !foreign
    }

    /// The panel is on screen: maximize hides it.
    pub fn ledger_shown(&self) -> bool {
        self.ledger_wanted() && self.maximized.is_none() && self.settings.is_none()
    }

    /// Each frame: which Skipper's view is on screen, the split's child,
    /// and the keys.
    pub fn ledger_settle(&mut self, cx: &mut Context<Self>) {
        self.ledger_start(cx);
        let active = self.active.clone().filter(|_| self.group.is_none());
        let view = self.ledger.view.clone();
        self.ledger.view = match active {
            // The split's child has the keys: the Skipper's view stays.
            Some(a)
                if view.as_ref().is_some_and(|sk| {
                    self.ledger.child.get(sk) == Some(&a) && self.coordinator_of(sk).is_some()
                }) =>
            {
                view
            }
            Some(a) if self.coordinator_of(&a).is_some() => Some(a),
            _ => None,
        };
        // A child that went gives its place to the next one, or the split closes.
        if let Some(sk) = self.ledger.view.clone()
            && let Some(child) = self.ledger.child.get(&sk).cloned()
            && self.find(&child).is_none()
        {
            match self.split_children(&sk).into_iter().next() {
                Some(next) => self.ledger.child.insert(sk, next),
                None => self.ledger.child.remove(&sk),
            };
        }
        self.ledger
            .child
            .retain(|sk, _| self.screens.iter().any(|s| s.info.id == *sk));
        if self.peek.is_none() {
            self.ledger.ours = None;
        }
        if self.keys == Keys::Ledger && (!self.ledger_shown() || self.ledger.folded) {
            self.keys = Keys::Terminal;
        }
        self.ledger.sig.set(self.ledger_sig());
    }

    // ---- The Skipper split ----

    /// The Skipper and the child on screen.
    fn split_pair(&self) -> Option<(String, String)> {
        let sk = self.ledger.view.clone()?;
        let child = self.ledger.child.get(&sk)?.clone();
        (self.group.is_none() && self.find(&child).is_some() && !self.peek_on())
            .then_some((sk, child))
    }

    /// The Skipper split's sessions, for the modes and the pane keys.
    pub fn ledger_split_ids(&self) -> Option<Vec<String>> {
        self.split_pair().map(|(sk, child)| vec![sk, child])
    }

    /// The Skipper split as a layout: the Skipper at the left, the child at the right.
    pub fn ledger_split(&self) -> Option<Layout> {
        let (sk, child) = self.split_pair()?;
        Some(Layout::Split {
            dir: SplitDir::Row,
            ratio: 0.5,
            a: Box::new(Layout::Pane { session: sk }),
            b: Box::new(Layout::Pane { session: child }),
        })
    }

    /// The room the panel takes from the panes.
    pub fn ledger_width(&self) -> f32 {
        match (self.ledger_shown(), self.ledger.folded) {
            (false, _) => 0.,
            (true, true) => RAIL,
            (true, false) => WIDTH,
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
        self.ledger
            .view
            .as_deref()
            .map(|sk| self.split_children(sk))
            .unwrap_or_default()
    }

    /// Shows `id` as the child of the Skipper on screen. It takes the keys.
    fn show_child(&mut self, id: &str) {
        let Some(sk) = self.ledger.view.clone() else {
            return;
        };
        if id == sk || self.find(id).is_none() {
            return;
        }
        self.ledger.child.insert(sk, id.to_owned());
        self.maximized = None;
        self.select(id);
        self.current = Some(format!("session:{id}"));
        self.keys = Keys::Terminal;
    }

    /// Closes the split. The child session keeps running, and the Skipper's pane takes the keys.
    fn close_split(&mut self) {
        let Some(sk) = self.ledger.view.clone() else {
            return;
        };
        self.ledger.child.remove(&sk);
        self.select(&sk);
        self.current = Some(format!("session:{sk}"));
        self.keys = Keys::Terminal;
    }

    /// The next or previous child, wrapping. With the split closed, the next
    /// key opens it on the first child and the previous key on the last.
    fn step_child(&mut self, next: bool) {
        let Some(sk) = self.ledger.view.clone() else {
            return;
        };
        let list = self.split_children(&sk);
        if list.is_empty() {
            return;
        }
        let now = self.ledger.child.get(&sk).cloned();
        let at = now.as_ref().and_then(|n| list.iter().position(|x| x == n));
        let to = match (at, next) {
            (None, true) => 0,
            (None, false) => list.len() - 1,
            (Some(i), true) => (i + 1) % list.len(),
            (Some(i), false) => (i + list.len() - 1) % list.len(),
        };
        if Some(&list[to]) != now.as_ref() || self.active.as_ref() != Some(&list[to]) {
            let id = list[to].clone();
            self.show_child(&id);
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

    fn set_tab(&mut self, tab: Tab) {
        if self.ledger.tab == tab {
            return;
        }
        self.ledger.tab = tab;
        self.ledger.lit = None;
        // The next read takes the schedules too.
        self.ledger.stamp.clear();
        store::set(
            TAB_KEY,
            Some(if tab == Tab::Schedules {
                "schedules"
            } else {
                "tasks"
            }),
        );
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

    /// A row's click or icon: a live pane shows in the Skipper split, so the
    /// Skipper's view stays. A result opens as Settings › Open with says.
    fn ledger_open(&mut self, t: Target, cx: &mut Context<Self>) {
        match &t {
            Target::Pane(id) => {
                let split = self
                    .ledger
                    .view
                    .as_ref()
                    .is_some_and(|sk| sk != id && self.find(id).is_some());
                if split {
                    self.show_child(id);
                } else if self.find(id).is_some() {
                    self.show_session(id);
                    self.keys = Keys::Terminal;
                }
            }
            Target::Skipper(_) => {
                if let Some(id) = self.target_session(&t) {
                    self.show_session(&id);
                    self.keys = Keys::Terminal;
                }
            }
            Target::Result(uid) => {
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
        let Some(lit) = &self.ledger.lit else { return };
        let at = if self.ledger.tab == Tab::Schedules {
            self.ledger_keys().iter().position(|k| k == lit)
        } else {
            let view = self.ledger_view_of(self.ledger_filter().as_deref());
            view.items
                .iter()
                .position(|i| matches!(i, Item::Line(l) if l.uid == *lit))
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
    fn ledger_enter(&mut self) {
        if self.ledger.folded {
            self.toggle_ledger();
        }
        self.keys = Keys::Ledger;
        self.kbd = true;
        self.ledger.stop = None;
        self.ledger.lit = self.ledger_lit();
        self.ledger_reveal();
    }

    /// The keys go back to the Skipper's pane.
    fn ledger_leave(&mut self) {
        self.keys = Keys::Terminal;
        self.ledger.stop = None;
        if let Some(sk) = self.ledger.view.clone() {
            self.select(&sk);
        }
    }

    /// The head's controls on screen, in Tab order.
    fn ledger_stops(&self) -> Vec<Stop> {
        let schedules = self.ledger.tab == Tab::Schedules;
        let need = self.ledger_view_of(self.ledger_filter().as_deref()).need > 0;
        let mut out = vec![Stop::Tasks, Stop::Schedules];
        if self.workspace.is_some() {
            out.push(Stop::Scope);
        }
        if need {
            out.push(Stop::Need);
        }
        if schedules && !self.live() {
            out.push(Stop::Add);
        }
        out.push(Stop::Fold);
        out
    }

    /// Tab and Shift+Tab: the head's controls, then the lit row. They stay in the panel.
    fn ledger_tab(&mut self, back: bool) {
        let stops = self.ledger_stops();
        // The lit row is the last stop.
        let n = stops.len() + 1;
        let at = match self.ledger.stop {
            Some(s) => stops.iter().position(|x| *x == s).unwrap_or(0),
            None => stops.len(),
        };
        let to = if back { (at + n - 1) % n } else { (at + 1) % n };
        self.ledger.stop = stops.get(to).copied();
        if self.ledger.stop.is_none() {
            self.ledger.lit = self.ledger_lit();
            self.ledger_reveal();
        }
    }

    /// A press on a control of the head.
    fn ledger_press(&mut self, stop: Stop, window: &mut Window, cx: &mut Context<Self>) {
        match stop {
            Stop::Tasks => self.set_tab(Tab::Tasks),
            Stop::Schedules => self.set_tab(Tab::Schedules),
            Stop::Scope => self.toggle_all_work(),
            Stop::Need => {
                // To the first row that needs the person.
                if self.ledger.folded {
                    self.toggle_ledger();
                }
                self.set_tab(Tab::Tasks);
                let view = self.ledger_view_of(self.ledger_filter().as_deref());
                self.ledger.lit = view.items.iter().find_map(|i| match i {
                    Item::Line(l) if l.need => Some(l.uid.clone()),
                    _ => None,
                });
                self.ledger.stop = None;
                self.ledger_reveal();
            }
            Stop::Add => self.run(
                crate::ui::Act::SettingsTab(crate::settings::Tab::Schedules),
                window,
                cx,
            ),
            Stop::Fold => self.toggle_ledger(),
        }
    }

    /// Enter on the lit row: its click.
    fn ledger_open_lit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lit) = self.ledger_lit() else { return };
        if lit.starts_with("sc:") {
            return self.run(
                crate::ui::Act::SettingsTab(crate::settings::Tab::Schedules),
                window,
                cx,
            );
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
        match key {
            "tab" => self.ledger_tab(shift),
            _ if shift => return false,
            "down" | "up" => self.ledger_step(key == "up"),
            "enter" | "space" if self.ledger.stop.is_some() => {
                if let Some(stop) = self.ledger.stop {
                    self.ledger_press(stop, window, cx);
                }
            }
            "enter" => self.ledger_open_lit(window, cx),
            "escape" => self.ledger_leave(),
            _ => {}
        }
        true
    }

    /// An app key that the Ledger takes: its own key, the child keys, and
    /// the list keys while it has the keys. Ctrl+Shift+Right from the
    /// Skipper's pane goes into the panel. False: the key keeps its meaning.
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
        if self.keys == Keys::Ledger {
            match key {
                "down" | "up" => self.ledger_step(key == "up"),
                "left" => self.ledger_leave(),
                // Ctrl+Shift+Enter opens the lit row, as Enter does. No pane to maximize from here.
                "enter" => self.ledger_open_lit(window, cx),
                "right" => {}
                _ => return false,
            }
            return true;
        }
        // Close pane in the split's child closes the split.
        if key == "w"
            && !self.peek_on()
            && self
                .split_pair()
                .is_some_and(|(_, child)| self.active.as_ref() == Some(&child))
        {
            self.close_split();
            return true;
        }
        if key != "right" {
            return false;
        }
        // From a project or fleet row, the key keeps its list meaning.
        let on_head = self.keys == Keys::Tree
            && self
                .current
                .as_deref()
                .is_some_and(|c| c.starts_with("project:") || c.starts_with("fleet:"));
        if on_head {
            return false;
        }
        self.ledger_enter();
        true
    }

    /// The schedules the panel's scope shows: all for the Skiff agent, else
    /// the ones of the project or fleet.
    fn shown_schedules(&self) -> Vec<&Summary> {
        let filter = self.ledger_filter();
        self.ledger
            .schedules
            .iter()
            .filter(|s| match &filter {
                None => true,
                Some(f) => {
                    s.schedule.owner.as_deref() == Some(f.as_str())
                        || s.schedule.project.as_deref() == Some(f.as_str())
                }
            })
            .collect()
    }
}
