//! Mission control: the crew as a picture over the whole window, as
//! `workspace/missionControl.ts` of the desktop app has it. Admiral stands
//! on top, a column for each Skipper, its agents under it as little
//! terminals. A fleet is one ground behind its columns. The lines come from
//! the crew and from the ledger: Admiral to a Skipper (a hand-off), a
//! Skipper to a pane (a task). A line takes its child's state color; what
//! needs you is amber and what failed is red, up to Admiral.
//!
//! Crew | Recorder at the right of the search: Crew is this picture; the
//! Recorder (`mission/recorder.rs`) puts one lane for each session on a
//! time axis. The choice is stored in `[appearance] mission_view`. The focus
//! mode key switches them.
//!
//! The layout (`mission/grid.rs`) comes from the data, in the sidebar's
//! order, and from the board's size. Drag or the wheel scrolls, Ctrl+wheel
//! zooms at the pointer, Home shows all of it. The panel under the canvas
//! shows the lit card: its last 12 screen lines, read-only text from skiffd,
//! its task, or a Skipper's hand-offs. One read a second, for the lit card
//! only.
//!
//! The keys: an arrow lights the nearest card that way, Enter goes to the
//! lit session. A click goes too. The Mission control key or Esc closes.
//! This client shows one Host, so the board has no Host frames.
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::{SystemTime, UNIX_EPOCH},
};

use gpui::{Bounds, Context, KeyDownEvent, Modifiers, Pixels, Point, Window};
use skiff_client::ledger::{self, Row};
use skiff_core::session::{Role, SessionInfo, SessionState};

use self::{
    layout::{BoardCommand, Dir, GFleet, GPlan, GProject, Graph, Mods, Placed, Pt, View},
};
use crate::{Keys, Workspace};

mod crew;
mod grid;
mod lanes;
mod layout;
mod recorder;

/// The search field's name among the window's fields.
pub const FIELD: &str = "mission.search";
/// The key of the Other cluster: the sessions in no project.
const OTHER: &str = "project:\0other";
/// The screen lines the panel reads.
const ROWS: u16 = 12;

/// The view on the board.
#[derive(Clone, Copy, PartialEq)]
pub enum Which {
    Crew,
    Recorder,
}

/// What a session's terminal looks like. Only `Working` folds; `Quiet` is one line in any case.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Waiting,
    Failed,
    Working,
    Quiet,
}

/// A connector's state: the child's, or the strongest under it.
#[derive(Clone, Copy, PartialEq)]
pub enum LinkState {
    Idle,
    Done,
    Working,
    Failed,
    Waiting,
}

/// A connector on the board. `dotted`: the parent waits, or holds a result it has not reported.
pub struct Link {
    pub pts: Vec<Pt>,
    pub state: LinkState,
    pub dotted: bool,
    pub dim: bool,
}

/// A state in its color: the word's key, the word, and the notes after it.
#[derive(Clone, Default)]
pub struct StateLine {
    pub key: &'static str,
    pub word: String,
    pub notes: String,
}

/// An agent's little terminal.
pub struct Tile {
    pub kind: Kind,
    pub name: String,
    pub icon: &'static str,
    pub work: String,
    pub state: StateLine,
    /// The time in the state, for the one-line look.
    pub at: String,
    /// The project's color.
    pub pc: u32,
    pub dim: bool,
    /// The lines its work takes, as measured.
    pub lines: usize,
}

/// The lines beside the face of Admiral or a Skipper.
pub struct Face {
    pub coordinator: bool,
    /// `None`: Admiral. Else the Skipper's scope.
    pub scope: Option<String>,
    pub title: String,
    pub fleet: bool,
    pub icon: &'static str,
    /// Its number key, 0 for none.
    pub num: usize,
    pub work: String,
    /// The work is what its program asks.
    pub ask: bool,
    pub state: StateLine,
    pub session: SessionState,
    pub dim: bool,
    /// The side a waiting face turns to.
    pub look: i8,
    /// The lines its title and its work take, as measured.
    pub lines: (usize, usize),
}

/// The name of a column or a fleet's ground that no Skipper names.
pub struct Head {
    pub name: String,
    pub fleet: bool,
    pub waits: usize,
    /// Its project, for the badge.
    pub project: Option<usize>,
    pub dim: bool,
    /// Its height, as measured.
    pub h: f32,
}

/// One project with nothing, on the strip: where it stands, unzoomed, from the strip's corner.
pub struct QuietItem {
    pub x: f32,
    pub y: f32,
    /// A fleet's name before its projects.
    pub fleet: Option<String>,
    pub project: Option<usize>,
    pub name: String,
}

/// The graph from the sessions, the projects and the ledger.
#[derive(Default)]
pub struct Model {
    pub g: Graph,
    /// Every session on the board by id: the cards, the Skippers and Admiral.
    pub sess: HashMap<String, usize>,
    /// Each cluster's project. Other has none.
    pub projects: HashMap<String, Option<usize>>,
    /// Each project cluster's sessions.
    pub members: HashMap<String, Vec<String>>,
    /// The ledger's rows that are not finished.
    pub ledger: Vec<Row>,
    /// A session's ledger task, for its work line and its string.
    pub rows: HashMap<String, usize>,
    /// The strings: from, to, and the ledger row that ties them.
    pub strs: Vec<(String, String, usize)>,
    /// The sessions the search leaves. `None`: no search.
    pub found: Option<HashSet<String>>,
    /// The open rows: tasks by owner, hand-offs by pane, every open hand-off,
    /// and a pane's hand-offs not yet finished, done ones too.
    pub tasks: HashMap<String, Vec<usize>>,
    pub handoffs: HashMap<String, Vec<usize>>,
    pub open: Vec<usize>,
    pub pane_handoffs: HashMap<String, Vec<usize>>,
}

/// The board as the last frame settled it.
#[derive(Default)]
pub struct Frame {
    pub m: Model,
    pub placed: Placed,
    pub tiles: HashMap<String, Tile>,
    pub faces: HashMap<String, Face>,
    pub heads: HashMap<String, Head>,
    /// The projects with nothing, as the strip holds them.
    pub quiet: Vec<QuietItem>,
    pub links: Vec<Link>,
    /// The Skippers the number keys pick, in order.
    pub numbered: Vec<String>,
    /// The cards that wait, in board order.
    pub waiting: Vec<String>,
    /// The canvas, as the frame was laid out for it.
    pub size: (f32, f32),
}

/// A press on the canvas: where it began, what was under it, and the view then.
#[derive(Clone)]
pub struct Pan {
    at: Point<Pixels>,
    /// The card or face under the pointer, for the click.
    id: Option<String>,
    /// The cluster whose head is under the pointer.
    head: Option<String>,
    moved: bool,
    vx: f32,
    vy: f32,
}

pub struct Mission {
    pub open: bool,
    which: Which,
    lit: Option<String>,
    v: View,
    /// The board just opened: the view starts at full size, from the top.
    fresh: bool,
    panel_open: bool,
    /// Where the keys were before the board took them.
    back: (Keys, Option<String>),
    /// When each session came into its state, Unix ms, as this client saw it.
    since: HashMap<String, u64>,
    seen: HashMap<String, SessionState>,
    pub frame: Frame,
    /// Where the canvas stood at the last paint.
    canvas: Rc<Cell<Bounds<Pixels>>>,
    pan: Option<Pan>,
    /// The line that a run of arrow moves keeps, from the card it lit.
    line: Option<(String, f32, f32)>,
    /// The session whose screen the panel shows, its lines, or why it has none.
    screen_for: Option<String>,
    screen: Result<Vec<String>, String>,
    reading: bool,
    ticking: bool,
    /// The pane the board maximized: when its maximize ends, the board opens again.
    max_return: Option<String>,
    rec: recorder::Recorder,
}

impl Mission {
    pub fn new() -> Self {
        let stored = skiff_core::config::client::load()
            .ok()
            .and_then(|c| c.appearance.mission_view);
        Self {
            open: false,
            which: if stored.as_deref() == Some("recorder") {
                Which::Recorder
            } else {
                Which::Crew
            },
            lit: None,
            v: View { x: 0., y: 0., z: 1. },
            fresh: false,
            panel_open: crate::store::get("skiff.mission.panel").as_deref() != Some("0"),
            back: (Keys::Terminal, None),
            since: HashMap::new(),
            seen: HashMap::new(),
            frame: Frame::default(),
            canvas: Default::default(),
            pan: None,
            line: None,
            screen_for: None,
            screen: Ok(Vec::new()),
            reading: false,
            ticking: false,
            max_return: None,
            rec: recorder::Recorder::new(),
        }
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// The time of day of `ms`, in the app's clock.
pub fn clock_time(ms: u64) -> String {
    let secs = (ms / 1000) as libc::time_t;
    // SAFETY: `localtime_r` writes only the `tm` it is given.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&secs, &mut tm);
        tm
    };
    if crate::timeset::hour12() {
        let h = match tm.tm_hour % 12 {
            0 => 12,
            h => h,
        };
        format!("{h}:{:02} {}", tm.tm_min, if tm.tm_hour < 12 { "AM" } else { "PM" })
    } else {
        format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
    }
}

/// "3 tasks": the count with its word, one or many.
fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The search matches when each of its words is in the text, letter after letter.
fn matches(query: &str, text: &str) -> bool {
    let hay: Vec<char> = text.to_lowercase().chars().collect();
    query.to_lowercase().split_whitespace().all(|token| {
        let mut at = 0;
        token.chars().all(|c| match hay[at..].iter().position(|h| *h == c) {
            Some(i) => {
                at += i + 1;
                true
            }
            None => false,
        })
    })
}

/// The program's own report of an agent whose turn ended in an error, not read yet.
fn reported_failed(s: &SessionInfo) -> bool {
    s.state == SessionState::Idle
        && s.unread
        && s.program_status.as_ref().is_some_and(|p| p.state == "error")
}

/// The agent exited with an error and its shell runs on.
fn agent_failed(s: &SessionInfo) -> bool {
    s.state != SessionState::Done && s.agent_exit.is_some_and(|c| c != 0 && c != 130)
}

/// The agent, its turn or its shell ended with an error.
pub fn failed(s: &SessionInfo) -> bool {
    s.state != SessionState::Waiting
        && (agent_failed(s)
            || reported_failed(s)
            || (s.state == SessionState::Done && s.exit_code.is_some_and(|c| c != 0)))
}

pub fn kind_of(s: &SessionInfo) -> Kind {
    match s.state {
        SessionState::Waiting => Kind::Waiting,
        _ if failed(s) => Kind::Failed,
        SessionState::Working => Kind::Working,
        _ => Kind::Quiet,
    }
}

/// What the program reports, when it says something.
fn reported_msg(s: &SessionInfo) -> Option<String> {
    let msg = s.program_status.as_ref()?.msg.as_deref()?.trim();
    (!msg.is_empty()).then(|| msg.to_owned())
}

/// How many subtasks the program reports, and how many of them wait.
fn children_note(s: &SessionInfo) -> String {
    let Some(kids) = s.program_status.as_ref().map(|p| &p.children) else {
        return String::new();
    };
    let waiting = kids.iter().filter(|c| c.state == "blocked").count();
    match (kids.len(), waiting) {
        (0, _) => String::new(),
        (_, 0) => count(kids.len(), "subtask", "subtasks"),
        (_, 1) => "1 subtask waits".into(),
        (_, n) => format!("{n} subtasks wait"),
    }
}

/// `waiting_cause` in plain words. A cause this client does not know shows no detail.
fn cause(s: &SessionInfo) -> &'static str {
    if s.state != SessionState::Waiting {
        return "";
    }
    match s.waiting_cause.as_deref() {
        Some("bell") => "bell",
        Some("prompt") => "approval",
        Some("title") => "action",
        Some("report") => "blocked",
        _ => "",
    }
}

/// A key the open board leaves to the app: F1, and Quit.
pub fn passes(key: &str, m: Modifiers, shortcut: bool) -> bool {
    key == "f1" && !m.control && !m.alt && !m.platform || shortcut && !m.alt && key == "q"
}

fn join(parts: &[&str]) -> String {
    parts
        .iter()
        .filter(|p| !p.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" · ")
}

impl Workspace {
    // ---- Time in state ----

    /// Each frame: when a session's state changed, as this client saw it.
    fn mission_track(&mut self) {
        let now = now_ms();
        let m = &mut self.mission;
        for s in &self.screens {
            match m.seen.insert(s.info.id.clone(), s.info.state) {
                Some(was) if was != s.info.state => {
                    m.since.insert(s.info.id.clone(), now);
                }
                _ => {}
            }
        }
        if m.seen.len() > self.screens.len() {
            let live: HashSet<&str> = self.screens.iter().map(|s| s.info.id.as_str()).collect();
            m.seen.retain(|id, _| live.contains(id.as_str()));
            m.since.retain(|id, _| live.contains(id.as_str()));
        }
    }

    /// How long the session is in its state. "": the client did not see the change.
    fn since_text(&self, s: &SessionInfo, now: u64) -> String {
        let Some(at) = self.mission.since.get(&s.id) else {
            return String::new();
        };
        let m = now.saturating_sub(*at) / 60_000;
        match m {
            0 => "now".into(),
            1..60 => format!("{m}m"),
            60..1440 => format!("{}h", (m as f64 / 60.).round()),
            _ => format!("{}d", (m as f64 / 1440.).round()),
        }
    }

    /// The state word's detail: the time in the state, or when it ended.
    fn detail(&self, s: &SessionInfo, now: u64) -> String {
        match s.state {
            SessionState::Working | SessionState::Waiting => self.since_text(s, now),
            SessionState::Done => self
                .mission
                .since
                .get(&s.id)
                .map(|at| clock_time(*at))
                .unwrap_or_default(),
            _ => String::new(),
        }
    }

    // ---- The model ----

    /// A card's name: Admiral's, "Skipper · gesher" for a Skipper, else the session's title.
    pub fn card_name(&self, s: &SessionInfo) -> String {
        self.task_title(s)
    }

    /// The Skipper whose rows these are: Admiral for `grand`, else the session with that scope.
    fn owner_of(&self, owner: &str) -> Option<usize> {
        if owner == ledger::GRAND {
            return self.admiral();
        }
        self.screens.iter().position(|s| {
            s.info.skipper.as_deref() == Some(owner) && s.info.state != SessionState::Done
        })
    }

    /// A project's sessions in tree order, less its Skipper, which has a card of its own.
    fn mission_sessions(&self, project: Option<usize>) -> Vec<usize> {
        let mut list: Vec<(usize, usize)> = self
            .screens
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.info.coordinator && s.info.skipper.is_none())
            .filter_map(|(i, s)| match (self.session_place(&s.info), project) {
                (Some(pl), Some(p)) if pl.project == p => Some((pl.worktree, i)),
                (None, None) => Some((0, i)),
                _ => None,
            })
            .collect();
        list.sort_by(|a, b| {
            let (x, y) = (&self.screens[a.1].info, &self.screens[b.1].info);
            a.0.cmp(&b.0)
                .then(x.started_at.cmp(&y.started_at))
                .then_with(|| x.id.cmp(&y.id))
        });
        list.into_iter().map(|(_, i)| i).collect()
    }

    /// What the search matches: project, agent, title, task and state. Other: its folder.
    fn match_text(&self, s: &SessionInfo, project: Option<usize>, row: Option<&Row>) -> String {
        let place = match project {
            Some(p) => self.projects[p].name.clone(),
            None => format!("other {}", s.cwd.display()),
        };
        format!(
            "{place} {} {} {} {:?}",
            crate::icons::agent_kind(s),
            self.card_name(s),
            row.map(Self::row_title).unwrap_or_default(),
            s.state,
        )
    }

    fn model(&self) -> Model {
        let admiral = self.admiral();
        let mut m = Model {
            ledger: self
                .mission_rows()
                .into_iter()
                .filter(|r| r.bucket != Some(ledger::FINISHED))
                .collect(),
            ..Model::default()
        };
        for (i, r) in m.ledger.iter().enumerate() {
            if r.kind == "task"
                && let Some(pane) = &r.pane_id
            {
                m.rows.insert(pane.clone(), i);
            }
        }
        let q = self.input_text(FIELD).trim().to_owned();
        let mut found = (!q.is_empty()).then(HashSet::new);
        if let Some(a) = admiral {
            m.sess.insert(self.screens[a].info.id.clone(), a);
        }
        let skipper_id = |scope: &str| {
            self.screens
                .iter()
                .position(|s| {
                    s.info.skipper.as_deref() == Some(scope) && s.info.state != SessionState::Done
                })
                .map(|i| (self.screens[i].info.id.clone(), i))
        };
        let mut cluster = |m: &mut Model, project: Option<usize>, skipper: Option<(String, usize)>| {
            let key = match project {
                Some(p) => format!("project:{}", self.projects[p].name),
                None => OTHER.to_owned(),
            };
            // The cards in tree order: the board mirrors the sidebar.
            let list = self.mission_sessions(project);
            let ids: Vec<String> = list.iter().map(|&i| self.screens[i].info.id.clone()).collect();
            m.projects.insert(key.clone(), project);
            m.members.insert(key.clone(), ids.clone());
            for &i in &list {
                let s = &self.screens[i].info;
                m.sess.insert(s.id.clone(), i);
                if let Some(found) = &mut found {
                    let row = m.rows.get(&s.id).map(|&r| &m.ledger[r]);
                    if matches(&q, &self.match_text(s, project, row)) {
                        found.insert(s.id.clone());
                    }
                }
            }
            if let Some((id, i)) = &skipper {
                m.sess.insert(id.clone(), *i);
            }
            // A plan heads the cards of its tasks in this cluster.
            let mut plans: Vec<GPlan> = Vec::new();
            for id in &ids {
                let parent = m.rows.get(id).and_then(|&r| m.ledger[r].parent.clone());
                let Some(plan) = parent.and_then(|uid| {
                    m.ledger.iter().find(|x| x.uid == uid && x.kind == "plan")
                }) else {
                    continue;
                };
                if plans.iter().any(|pl| pl.uid == plan.uid) {
                    continue;
                }
                let of_plan = |t: &&String| {
                    m.rows.get(*t).is_some_and(|&r| m.ledger[r].parent.as_deref() == Some(&plan.uid))
                };
                let cards: Vec<String> = ids.iter().filter(of_plan).cloned().collect();
                let done = cards
                    .iter()
                    .filter(|t| m.rows.get(*t).is_some_and(|&r| m.ledger[r].state == "done"))
                    .count();
                plans.push(GPlan {
                    uid: plan.uid.clone(),
                    title: Self::row_title(plan),
                    cards,
                    done,
                });
            }
            GProject {
                key,
                skipper: skipper.map(|s| s.0),
                cards: ids,
                plans,
            }
        };

        // The sidebar's order: each fleet with its projects, then the projects in no fleet.
        let mut fleets: Vec<(String, Vec<usize>)> = Vec::new();
        let mut loose: Vec<usize> = Vec::new();
        for (i, p) in self.projects.iter().enumerate() {
            if !self.shows(p) {
                continue;
            }
            match &p.fleet {
                None => loose.push(i),
                Some(f) => match fleets.iter_mut().find(|(n, _)| n == f) {
                    Some(s) => s.1.push(i),
                    None => fleets.push((f.clone(), vec![i])),
                },
            }
        }
        let mut g = Graph {
            admiral: admiral.map(|a| self.screens[a].info.id.clone()),
            ..Graph::default()
        };
        for (fleet, projects) in fleets {
            let key = format!("fleet:{fleet}");
            let skipper = skipper_id(&key);
            if let Some((id, i)) = &skipper {
                m.sess.insert(id.clone(), *i);
            }
            let projects = projects
                .into_iter()
                .map(|p| {
                    let sk = skipper_id(&self.projects[p].name);
                    cluster(&mut m, Some(p), sk)
                })
                .collect();
            g.fleets.push(GFleet {
                key,
                skipper: skipper.map(|s| s.0),
                projects,
            });
        }
        for p in loose {
            let sk = skipper_id(&self.projects[p].name);
            let c = cluster(&mut m, Some(p), sk);
            g.projects.push(c);
        }
        if !self.mission_sessions(None).is_empty() {
            let c = cluster(&mut m, None, None);
            g.projects.push(c);
        }
        if let Some(found) = &mut found {
            for (id, &i) in &m.sess {
                let s = &self.screens[i].info;
                if (s.coordinator || s.skipper.is_some())
                    && matches(&q, &format!("{} {:?}", self.card_name(s), s.state))
                {
                    found.insert(id.clone());
                }
            }
        }

        // The strings. A hand-off ties Admiral to the Skipper it went to; a task ties its owner to its pane.
        // A result the parent reported has no string.
        let admiral_id = g.admiral.clone();
        for (i, r) in m.ledger.iter().enumerate() {
            let Some(pane) = r.pane_id.as_ref().filter(|p| m.sess.contains_key(*p)) else {
                continue;
            };
            if r.state == "done" && r.reported_at.is_some() {
                continue;
            }
            let from = match r.kind.as_str() {
                "handoff" => admiral_id.clone(),
                "task" => self.owner_of(&r.owner).map(|i| self.screens[i].info.id.clone()),
                _ => None,
            };
            if let Some(from) = from.filter(|f| m.sess.contains_key(f) && f != pane) {
                m.strs.push((from, pane.clone(), i));
            }
        }
        // The open rows, indexed once.
        for (i, r) in m.ledger.iter().enumerate() {
            if r.kind == "handoff"
                && let Some(p) = &r.pane_id
            {
                m.pane_handoffs.entry(p.clone()).or_default().push(i);
            }
            if r.state == "done" {
                continue;
            }
            match r.kind.as_str() {
                "task" => m.tasks.entry(r.owner.clone()).or_default().push(i),
                "handoff" => {
                    m.open.push(i);
                    if let Some(p) = &r.pane_id {
                        m.handoffs.entry(p.clone()).or_default().push(i);
                    }
                }
                _ => {}
            }
        }
        m.g = g;
        m.found = found;
        m
    }

    // ---- What stands on a card ----

    /// An agent's state: the word the Skippers list uses, or how a shell ended.
    fn word_of(&self, s: &SessionInfo) -> (&'static str, &'static str) {
        match kind_of(s) {
            Kind::Waiting => ("needs", "Needs you"),
            Kind::Failed => ("failed", "Failed"),
            Kind::Working => ("working", "Working"),
            Kind::Quiet if s.state == SessionState::Done => ("done", "Exited"),
            Kind::Quiet if s.unread => ("done", "Done"),
            Kind::Quiet if s.role == Role::Shell => ("idle", "At the prompt"),
            Kind::Quiet => ("idle", "Idle"),
        }
    }

    /// A Skipper's state word, as the Skippers list has it.
    fn skipper_word(&self, s: &SessionInfo) -> (&'static str, &'static str) {
        let exited = s.state == SessionState::Done || s.agent_exit.is_some();
        match s.state {
            SessionState::Waiting => ("needs", "Needs you"),
            SessionState::Working => ("working", "Working"),
            _ if s.unread => ("done", "Done"),
            _ if !exited => ("idle", "Idle"),
            _ => ("exited", "Agent exited"),
        }
    }

    /// What an agent is on: what its program reports while it needs you or
    /// failed, else its task. "" when that says no more than its name.
    fn work_of(&self, s: &SessionInfo, name: &str, row: Option<&Row>) -> String {
        let task = row.map(Self::row_title).unwrap_or_default();
        let note = crate::view::status_note(s).unwrap_or_default();
        let code = s.exit_code.filter(|c| *c != 0).or(s.agent_exit.filter(|c| *c != 0));
        let text = match kind_of(s) {
            Kind::Waiting => reported_msg(s).or((!note.is_empty()).then_some(note)).unwrap_or(task),
            Kind::Failed => reported_msg(s)
                .or(code.map(|c| format!("Exited with {c}")))
                .unwrap_or(task),
            _ if !note.is_empty() => note,
            _ if !task.is_empty() => task,
            _ if s.role == Role::Shell => s.foreground_program.clone().unwrap_or_default(),
            _ => String::new(),
        };
        if text == name { String::new() } else { text }
    }

    fn tile(&self, m: &Model, s: &SessionInfo, now: u64) -> Tile {
        let name = self.card_name(s);
        let row = m.rows.get(&s.id).map(|&r| &m.ledger[r]);
        let work = self.work_of(s, &name, row);
        let (key, word) = self.word_of(s);
        let kind = kind_of(s);
        let detail = if kind == Kind::Failed {
            self.since_text(s, now)
        } else {
            self.detail(s, now)
        };
        let project = self.session_place(s).map(|pl| &self.projects[pl.project]);
        let unfound = m.found.as_ref().is_some_and(|f| !f.contains(&s.id));
        Tile {
            kind,
            icon: crate::icons::agent_kind(s),
            state: StateLine {
                key,
                word: word.to_owned(),
                notes: join(&[
                    if work.is_empty() { cause(s) } else { "" },
                    &detail,
                    &children_note(s),
                ]),
            },
            at: self.since_text(s, now),
            pc: self.project_color(project),
            // An exited session dims, and so does what the search leaves out. A failure stays in its color.
            dim: if failed(s) {
                unfound
            } else {
                s.state == SessionState::Done || unfound
            },
            name,
            work,
            lines: 0,
        }
    }

    fn face_of(&self, m: &Model, s: &SessionInfo, num: usize, now: u64) -> Face {
        let scope = if s.coordinator { None } else { s.skipper.clone() };
        let owner = scope.as_deref().unwrap_or(ledger::GRAND);
        let none = Vec::new();
        let tasks = m.tasks.get(owner).unwrap_or(&none);
        let handoffs = if s.coordinator {
            &m.open
        } else {
            m.handoffs.get(&s.id).unwrap_or(&none)
        };
        let current = (if s.coordinator { None } else { handoffs.first() })
            .or(tasks.first())
            .or(handoffs.first());
        let note = crate::view::status_note(s).unwrap_or_default();
        let ask = if s.state == SessionState::Waiting {
            reported_msg(s).unwrap_or_else(|| note.clone())
        } else {
            String::new()
        };
        let asks = !ask.is_empty();
        let work = if asks {
            ask
        } else {
            current.map(|&r| Self::row_title(&m.ledger[r])).unwrap_or_default()
        };
        let waits = tasks
            .iter()
            .filter(|&&r| {
                m.ledger[r]
                    .pane_id
                    .as_deref()
                    .and_then(|p| self.screens.iter().find(|x| x.info.id == p))
                    .is_some_and(|x| x.info.state == SessionState::Waiting)
            })
            .count();
        let counts = [
            if s.coordinator && !handoffs.is_empty() {
                count(handoffs.len(), "hand-off", "hand-offs")
            } else {
                String::new()
            },
            if tasks.is_empty() { String::new() } else { count(tasks.len(), "task", "tasks") },
            if waits > 0 { format!("{waits} waiting") } else { String::new() },
        ];
        let (key, word) = self.skipper_word(s);
        let unfound = m.found.as_ref().is_some_and(|f| !f.contains(&s.id));
        Face {
            coordinator: s.coordinator,
            // Under its face, a Skipper goes by its project or its fleet.
            title: match &scope {
                None => self.card_name(s),
                Some(sc) => sc.strip_prefix("fleet:").unwrap_or(sc).to_owned(),
            },
            fleet: scope.as_deref().is_some_and(|sc| sc.starts_with("fleet:")),
            icon: crate::icons::agent_kind(s),
            num,
            state: StateLine {
                key,
                word: word.to_owned(),
                notes: join(&[
                    if asks { "" } else { cause(s) },
                    &self.detail(s, now),
                    if asks || s.state == SessionState::Waiting { "" } else { &note },
                    &children_note(s),
                    &counts[0],
                    &counts[1],
                    &counts[2],
                ]),
            },
            session: s.state,
            dim: if failed(s) { unfound } else { s.state == SessionState::Done || unfound },
            look: 1,
            lines: (1, 1),
            scope,
            work,
            ask: asks,
        }
    }

    /// The Skippers the number keys pick: Admiral, the fleets' Skippers, the projects'.
    fn numbered_skippers(&self) -> Vec<String> {
        let mut out: Vec<usize> = self.admiral().into_iter().collect();
        let mut fleets: Vec<&str> = Vec::new();
        for p in &self.projects {
            if let Some(f) = p.fleet.as_deref()
                && !fleets.contains(&f)
            {
                fleets.push(f);
            }
        }
        out.extend(fleets.iter().filter_map(|f| self.skipper_of(&format!("fleet:{f}"))));
        out.extend(self.projects.iter().filter_map(|p| self.skipper_of(&p.name)));
        out.into_iter()
            .take(9)
            .map(|i| self.screens[i].info.id.clone())
            .collect()
    }

    // ---- The connectors ----

    /// The connectors. The picture has one from Admiral to each Skipper that
    /// has no fleet Skipper, from a fleet Skipper to its project Skippers,
    /// and from a Skipper to its agents. The ledger has one from an owner to
    /// the pane its work went to; it takes the place of the picture's where
    /// they are the same. Solid: work runs on the child's side, or the line
    /// is the picture's own. Dotted: the parent waits on a hand-off it sent,
    /// or on a task whose child ended its turn, or holds a result it has not
    /// reported yet. The color is the child's state, or the strongest under
    /// it, so Needs you traces up to its Skipper and to Admiral.
    fn links(&self, m: &Model, p: &Placed, dim: &dyn Fn(&str) -> bool) -> Vec<Link> {
        let mut kids: HashMap<&str, Vec<&str>> = HashMap::new();
        let mut crew: Vec<(String, String)> = Vec::new();
        for (id, a) in &p.at {
            let from = if p.faces.contains_key(id) {
                a.owner.clone().or(m.g.admiral.clone())
            } else {
                a.rail.as_ref().map(|r| r.0.clone())
            };
            if let Some(from) = from {
                crew.push((from, id.clone()));
            }
        }
        for (from, to) in &crew {
            kids.entry(from).or_default().push(to);
        }
        for (from, to, r) in &m.strs {
            if m.ledger[*r].state != "done" {
                kids.entry(from).or_default().push(to);
            }
        }
        let rank = |s: LinkState| match s {
            LinkState::Done | LinkState::Idle => 0,
            LinkState::Working => 1,
            LinkState::Failed => 2,
            LinkState::Waiting => 3,
        };
        // The strongest of a session and what is under it. A child's own work
        // stays the child's: only a need or a failure goes up.
        fn state_of<'a>(
            id: &'a str,
            known: &mut HashMap<&'a str, LinkState>,
            kids: &HashMap<&'a str, Vec<&'a str>>,
            own: &dyn Fn(&str) -> LinkState,
            rank: &dyn Fn(LinkState) -> u8,
        ) -> LinkState {
            if let Some(was) = known.get(id) {
                return *was;
            }
            let mut state = own(id);
            known.insert(id, state);
            for k in kids.get(id).map(Vec::as_slice).unwrap_or_default() {
                let c = state_of(k, known, kids, own, rank);
                if rank(c) > 1 && rank(c) > rank(state) {
                    state = c;
                }
            }
            known.insert(id, state);
            state
        }
        let own = |id: &str| {
            let Some(s) = m.sess.get(id).map(|&i| &self.screens[i].info) else {
                return LinkState::Idle;
            };
            match kind_of(s) {
                Kind::Waiting => LinkState::Waiting,
                Kind::Failed => LinkState::Failed,
                Kind::Working => LinkState::Working,
                Kind::Quiet if s.state == SessionState::Done => LinkState::Done,
                Kind::Quiet => LinkState::Idle,
            }
        };
        let mut known = HashMap::new();
        let mut links = Vec::new();
        let mut done: HashSet<String> = HashSet::new();
        // Two rows to one child: the open one draws, a result waits under it.
        let mut strs: Vec<&(String, String, usize)> = m.strs.iter().collect();
        strs.sort_by_key(|(_, _, r)| m.ledger[*r].state == "done");
        for (from, to, r) in strs {
            // Admiral's hand-off to a Skipper of a fleet shows on the fleet Skipper's line to it.
            let from = if p.faces.contains_key(to) && Some(from) == m.g.admiral.as_ref() {
                p.at(to).and_then(|a| a.owner.clone()).unwrap_or_else(|| from.clone())
            } else {
                from.clone()
            };
            let key = format!("{from}>{to}");
            if done.contains(&key) {
                continue;
            }
            let Some(pts) = grid::route(p, &from, to) else {
                continue;
            };
            done.insert(key);
            let row = &m.ledger[*r];
            let child = m.sess.get(to).map(|&i| self.screens[i].info.state);
            let (result, dotted) = if row.state == "done" {
                (true, true)
            } else if row.kind == "handoff" {
                (false, row.state == "sent")
            } else {
                let busy = matches!(child, Some(SessionState::Working | SessionState::Waiting));
                (false, !busy)
            };
            links.push(Link {
                pts,
                state: if result {
                    LinkState::Done
                } else {
                    state_of(to, &mut known, &kids, &own, &rank)
                },
                dotted,
                dim: dim(to),
            });
        }
        for (from, to) in &crew {
            let key = format!("{from}>{to}");
            if done.contains(&key) {
                continue;
            }
            if let Some(pts) = grid::route(p, from, to) {
                links.push(Link {
                    pts,
                    state: state_of(to, &mut known, &kids, &own, &rank),
                    dotted: false,
                    dim: dim(to),
                });
            }
        }
        // From idle and done over working and failed to waiting, so where connectors share a run the strongest state shows.
        links.sort_by_key(|l| rank(l.state));
        links
    }

    // ---- The frame ----

    /// The room the canvas has, before it was painted once: the window less the bars and the panel.
    fn canvas_guess(&self, window: &Window) -> (f32, f32) {
        let v = window.viewport_size();
        let bar = if self.menu_now == "menu-bar" && !self.modes_on() { 28. } else { 0. };
        let foot = if self.modes_on() { 0. } else { 32. };
        let panel = if self.mission.panel_open { 20. + crew::PANEL_BODY } else { 20. };
        (
            f32::from(v.width),
            (f32::from(v.height) - self.title_h() - bar - 48. - foot - panel).max(0.),
        )
    }

    fn canvas_size(&self, window: &Window) -> (f32, f32) {
        let b = self.mission.canvas.get();
        if b.size.width > gpui::px(0.) {
            (f32::from(b.size.width), f32::from(b.size.height))
        } else {
            self.canvas_guess(window)
        }
    }

    /// Each frame. The board follows the sessions, the ledger and its size.
    pub fn mission_settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mission_track();
        // A pane the board maximized shows its panes again: the board comes back.
        if let Some(id) = self.mission.max_return.clone() {
            if self.active.as_deref() != Some(id.as_str()) || self.settings.is_some() {
                self.mission.max_return = None;
            } else if self.maximized.is_none() && !self.mission.open {
                self.mission.max_return = None;
                self.open_mission(cx);
            }
        }
        if !self.mission.open {
            return;
        }
        // Something took the place of the board: it goes.
        if self.settings.is_some() {
            return self.close_mission(None, false);
        }
        if self.mission.which == Which::Recorder {
            return self.recorder_settle(window, cx);
        }
        let (cw, ch) = self.canvas_size(window);
        let now = now_ms();
        let width = cw.floor().max(320.);
        let m = self.model();
        let ties: Vec<(String, String)> =
            m.strs.iter().map(|(a, b, _)| (a.clone(), b.clone())).collect();
        let plan = grid::plan_graph(&m.g, width, &ties);
        let numbered = self.numbered_skippers();
        let mut frame = Frame {
            numbered,
            size: (cw, ch),
            ..Frame::default()
        };
        let sizes = self.measure(&m, &plan, &mut frame, now, window);
        let placed = grid::layout_graph(&plan, &sizes, ch.floor());
        self.place_heads(&m, &sizes, &placed, &mut frame);
        // The side a waiting face turns to: the task it waits on.
        let ids: Vec<String> = frame.faces.keys().cloned().collect();
        for id in ids {
            let child = m
                .strs
                .iter()
                .filter(|(from, _, _)| *from == id)
                .map(|(_, to, _)| to)
                .max_by_key(|to| {
                    m.sess.get(*to).is_some_and(|&i| self.screens[i].info.state == SessionState::Waiting)
                });
            let look = match (child.and_then(|c| placed.card(c)), placed.card(&id)) {
                (Some(k), Some(r)) if k.mid().0 < r.mid().0 => -1,
                _ => 1,
            };
            if let Some(f) = frame.faces.get_mut(&id) {
                f.look = look;
            }
        }
        let dim = |id: &str| {
            frame.tiles.get(id).map(|t| t.dim).or(frame.faces.get(id).map(|f| f.dim)).unwrap_or(false)
        };
        frame.links = self.links(&m, &placed, &dim);
        frame.waiting = placed
            .cards
            .iter()
            .filter(|(id, _)| {
                m.sess.get(id).is_some_and(|&i| self.screens[i].info.state == SessionState::Waiting)
            })
            .map(|(id, _)| id.clone())
            .collect();
        // The light stays on a card of the board.
        let mi = &mut self.mission;
        if !mi.lit.as_deref().is_some_and(|l| placed.card(l).is_some()) {
            let old = mi.lit.as_deref().and_then(|l| mi.frame.placed.card(l));
            mi.lit = layout::nav_nearest(&placed.cards, old.map_or((0., 0.), |r| r.mid()), None);
            mi.screen_for = None;
        }
        if mi.fresh {
            mi.fresh = false;
            mi.v = View { x: 0., y: 0., z: 1. };
        }
        mi.v = layout::clamp_view(mi.v, placed.w, placed.h, cw, ch);
        frame.m = m;
        frame.placed = placed;
        mi.frame = frame;
        if mi.screen_for != mi.lit {
            mi.screen_for = mi.lit.clone();
            mi.screen = Ok(Vec::new());
            self.mission_read(cx);
        }
    }

    // ---- Open and close ----

    pub fn toggle_mission(&mut self, cx: &mut Context<Self>) {
        if self.mission.open {
            self.close_mission(None, false);
        } else {
            self.open_mission(cx);
        }
    }

    /// The board takes the window, lit on the focused session.
    pub fn open_mission(&mut self, cx: &mut Context<Self>) {
        if self.mission.open {
            return;
        }
        self.menu = None;
        self.ctx = None;
        self.bar = None;
        if self.palette.is_some() {
            self.toggle_palette();
        }
        self.close_find();
        let m = &mut self.mission;
        m.open = true;
        m.fresh = true;
        m.back = (self.keys.clone(), self.current.clone());
        m.lit = self.active.clone();
        m.screen_for = None;
        m.pan = None;
        m.line = None;
        m.rec.opened(self.active.clone());
        // The search stays until Esc clears it, so a close and an open keep it.
        let text = self.input_text(FIELD).to_owned();
        self.input_set(FIELD, &text, false);
        if !self.mission.ticking {
            self.mission.ticking = true;
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(1))
                        .await;
                    let open = this.update(cx, |view, cx| {
                        if view.mission.open {
                            view.mission_read(cx);
                            cx.notify();
                        } else {
                            view.mission.ticking = false;
                        }
                        view.mission.open
                    });
                    if !open.unwrap_or(false) {
                        break;
                    }
                }
            })
            .detach();
        }
    }

    /// `go`: the session to show. `max`: maximize its pane. Without `go`,
    /// back to the panes as they were, with the keys where they were.
    pub fn close_mission(&mut self, go: Option<String>, max: bool) {
        if !self.mission.open {
            return;
        }
        self.mission.open = false;
        self.mission.pan = None;
        self.mission.reading = false;
        if self.input_focus.as_deref() == Some(FIELD) {
            self.input_focus = None;
        }
        match go {
            Some(id) if self.find(&id).is_some() => {
                self.show_session(&id);
                self.keys = Keys::Terminal;
                if max && self.maximized.is_none() {
                    self.toggle_maximize();
                    if self.maximized.is_some() {
                        self.mission.max_return = Some(id);
                    }
                }
            }
            _ => {
                let (keys, current) = self.mission.back.clone();
                self.keys = keys;
                if current.is_some() {
                    self.current = current;
                }
            }
        }
    }

    /// Shows Crew or the Recorder. `store`: a change by the person, kept in the config.
    fn set_mission_view(&mut self, which: Which, store: bool, cx: &mut Context<Self>) {
        if store && which != self.mission.which && !self.live() {
            let name = if which == Which::Recorder { "recorder" } else { "crew" };
            self.bg(
                cx,
                move || skiff_core::config::set_mission_view(name).map_err(|e| e.to_string()),
                |this, done, _| {
                    if let Err(e) = done {
                        this.error = Some(e);
                    }
                },
            );
        }
        if which != self.mission.which {
            self.mission.which = which;
            self.mission.fresh = true;
            self.mission.canvas.set(Bounds::default());
            let lit = self.mission.lit.clone();
            self.mission.rec.opened(lit);
        }
    }

    // ---- The panel's screen ----

    /// Reads the lit card's screen. One read a second, for that card only.
    fn mission_read(&mut self, cx: &mut Context<Self>) {
        let m = &mut self.mission;
        if !m.open || m.which != Which::Crew || m.reading || !m.panel_open {
            return;
        }
        let Some(id) = m.screen_for.clone().filter(|id| m.frame.m.sess.contains_key(id) || m.frame.m.sess.is_empty()) else {
            return;
        };
        m.reading = true;
        let session = id.clone();
        self.bg_client(
            cx,
            move |client| async move {
                client.screen(&session, ROWS).await.map_err(|e| e.to_string())
            },
            move |this, lines, _| {
                let m = &mut this.mission;
                m.reading = false;
                if !m.open || m.screen_for.as_deref() != Some(id.as_str()) {
                    return;
                }
                m.screen = lines.map_err(|e| {
                    // An older skiffd does not know the request.
                    if e.contains("unknown variant") || e.contains("bad request") {
                        "Update skiffd to see screens.".to_owned()
                    } else {
                        e
                    }
                });
            },
        );
    }

    fn toggle_mission_panel(&mut self, cx: &mut Context<Self>) {
        let m = &mut self.mission;
        m.panel_open = !m.panel_open;
        crate::store::set("skiff.mission.panel", Some(if m.panel_open { "1" } else { "0" }));
        self.mission_read(cx);
    }

    // ---- The view ----

    fn mission_clamp(&mut self) {
        let m = &mut self.mission;
        let (cw, ch) = m.frame.size;
        m.v = layout::clamp_view(m.v, m.frame.placed.w, m.frame.placed.h, cw, ch);
    }

    /// The whole board: from the top, smaller when it is taller than the view.
    fn mission_fit(&mut self) {
        let m = &mut self.mission;
        let (cw, ch) = m.frame.size;
        let (w, h) = (m.frame.placed.w.max(1.), m.frame.placed.h.max(1.));
        let z = (cw / w).min(ch / h).min(1.);
        m.v = View { x: 0., y: 0., z: z.max(layout::ZOOM_MIN) };
        self.mission_clamp();
    }

    /// The zoom changed by `f`, with the board's point under `at` held there.
    fn mission_zoom(&mut self, f: f32, at: Option<(f32, f32)>) {
        let m = &mut self.mission;
        let (cw, ch) = m.frame.size;
        let (px, py) = at.unwrap_or((cw / 2., ch / 2.));
        m.v = layout::zoom_view(m.v, f, px, py);
        self.mission_clamp();
    }

    /// `pan`: bring the card into view, for keys. The pointer is already on it.
    fn mission_light(&mut self, id: Option<String>, pan: bool, cx: &mut Context<Self>) {
        let Some(id) = id else { return };
        let m = &mut self.mission;
        let Some(r) = m.frame.placed.card(&id) else {
            return;
        };
        if pan {
            let (cw, ch) = m.frame.size;
            m.v = layout::reveal(m.v, r, cw, ch, 16.);
        }
        if m.lit.as_deref() != Some(id.as_str()) {
            m.lit = Some(id.clone());
            m.screen_for = Some(id);
            m.screen = Ok(Vec::new());
            self.mission_clamp();
            self.mission_read(cx);
        } else {
            self.mission_clamp();
        }
    }

    /// The next waiting card after the lit one, around the board.
    fn next_waiting_card(&self) -> Option<String> {
        let ids = &self.mission.frame.waiting;
        let i = ids.iter().position(|id| Some(id) == self.mission.lit.as_ref());
        ids.get(i.map_or(0, |i| (i + 1) % ids.len())).cloned()
    }

    /// To the lit card's session, maximized or not.
    fn mission_go(&mut self, max: bool) {
        if let Some(id) = self.mission.lit.clone().filter(|id| self.find(id).is_some()) {
            self.close_mission(Some(id), max);
        }
    }

    /// An arrow: the nearest card that way on the board. At the edge, the light stays.
    fn mission_move(&mut self, dir: Dir, cx: &mut Context<Self>) {
        let m = &self.mission;
        let cards = &m.frame.placed.cards;
        let Some((lit, r)) = m.lit.clone().and_then(|l| Some((l.clone(), m.frame.placed.card(&l)?))) else {
            let first = layout::nav_nearest(cards, (0., 0.), None);
            return self.mission_light(first, true, cx);
        };
        let at = match &m.line {
            Some((id, x, y)) if *id == lit => (*x, *y),
            _ => r.mid(),
        };
        let Some(id) = layout::nav_move(cards, &lit, dir, at) else {
            return;
        };
        let Some(n) = m.frame.placed.card(&id) else {
            return;
        };
        let v = matches!(dir, Dir::Up | Dir::Down);
        self.mission.line = Some((
            id.clone(),
            if v { at.0 } else { n.mid().0 },
            if v { n.mid().1 } else { at.1 },
        ));
        self.mission_light(Some(id), true, cx);
    }

    /// The number keys here: the Skipper card with that number, as a click on it.
    fn pick_skipper(&mut self, n: usize, cx: &mut Context<Self>) {
        let Some(id) = self.mission.frame.numbered.get(n - 1).cloned() else {
            return;
        };
        if self.mission.which == Which::Crew && self.mission.frame.placed.card(&id).is_none() {
            return;
        }
        self.mission_light(Some(id.clone()), false, cx);
        self.close_mission(Some(id), false);
    }

    /// The search key: into the search, or back out to the board. The search stays.
    fn toggle_mission_search(&mut self) {
        if self.input_focus.as_deref() == Some(FIELD) {
            self.input_focus = None;
        } else {
            let text = self.input_text(FIELD).to_owned();
            self.input_open_selected(FIELD, &text);
        }
    }

    /// The board menu: the layout as a whole.
    fn mission_menu(&mut self) {
        let m = &self.mission;
        let o = m.canvas.get().origin;
        let at = match m.lit.as_deref().and_then(|l| m.frame.placed.card(l)) {
            Some(r) => gpui::point(
                o.x + gpui::px(r.x * m.v.z + m.v.x),
                o.y + gpui::px((r.y + r.h) * m.v.z + m.v.y),
            ),
            None => o,
        };
        self.ctx = Some(crate::ui::CtxMenu {
            title: "MISSION CONTROL".into(),
            entries: vec![crate::ui::Entry::Item(crate::ui::Item {
                icon: None,
                glyph: false,
                flip: false,
                label: "Fit".into(),
                hint: "Home".into(),
                key: None,
                danger: false,
                disabled: false,
                act: crate::ui::Act::Key("home"),
            })],
            at,
            pc: self.tokens.text_3,
            ..Default::default()
        });
    }

    // ---- The keys ----

    /// Runs a board command. `false`: the board has no such command.
    fn mission_run(&mut self, cmd: BoardCommand, window: &mut Window, cx: &mut Context<Self>) -> bool {
        use BoardCommand as C;
        // The Recorder takes the moves, the acts and the time keys while it shows.
        if self.mission.which == Which::Recorder && self.recorder_run(cmd, cx) {
            return true;
        }
        match cmd {
            C::Move(dir) => self.mission_move(dir, cx),
            C::Go | C::GoAlt => self.mission_go(false),
            C::GoMax => self.mission_go(true),
            C::View => {
                let next = if self.mission.which == Which::Crew {
                    Which::Recorder
                } else {
                    Which::Crew
                };
                self.set_mission_view(next, true, cx);
            }
            C::PageBack | C::PageFwd | C::End => return false,
            C::Fit => self.mission_fit(),
            C::ZoomIn => self.mission_zoom(1.2, None),
            C::ZoomOut => self.mission_zoom(1. / 1.2, None),
            C::Close => self.close_mission(None, false),
            // Esc: the search clears, and the keys go back to the board's lit card or lane.
            C::ClearSearch => {
                self.input_focus = None;
                self.input_put(FIELD, "");
            }
            C::Search => self.toggle_mission_search(),
            C::NextWaiting => {
                let next = self.next_waiting_card();
                self.mission_light(next, true, cx);
            }
            C::Panel => self.toggle_mission_panel(cx),
            C::Menu => self.mission_menu(),
            C::Settings => {
                self.close_mission(None, false);
                self.open_settings(cx);
            }
            // Settings › Usage, as the top bar cell opens it.
            C::Usage => {
                self.close_mission(None, false);
                self.open_settings_at(crate::settings::Tab::Usage, cx);
            }
            C::Skipper => match self.admiral() {
                Some(i) => {
                    let id = self.screens[i].info.id.clone();
                    self.close_mission(Some(id), false);
                }
                None => {
                    self.close_mission(None, false);
                    self.start_admiral();
                }
            },
        }
        let _ = window;
        true
    }

    /// The app action a key of the keymap means here, by its key after Ctrl+Shift.
    fn mission_action(key: &str, alt: bool) -> Option<&'static str> {
        Some(match (alt, key) {
            (false, "p") => "palette",
            (false, "a") => "mission-control",
            (false, "enter") => "maximize",
            (false, "e") => "focus-mode",
            (false, "j") => "next-waiting",
            (false, "m") => "project-menu",
            (false, "," | "<") => "settings",
            (false, "." | ">") => "usage",
            (false, "l") => "skiff-agent",
            (false, "down") => "session-next",
            (false, "up") => "session-prev",
            (false, "left") => "list-project",
            (false, "right") => "list-back",
            (true, "l") | (false, "ledger") => "ledger",
            _ => return None,
        })
    }

    /// A key while the board is open, on the board and in its search. True:
    /// the board took it. False: the search field has it as text.
    pub fn mission_key(
        &mut self,
        e: &KeyDownEvent,
        key: &str,
        shortcut: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let m: Modifiers = e.keystroke.modifiers;
        let in_search = self.input_focus.as_deref() == Some(FIELD);
        let has_text = !self.input_text(FIELD).is_empty();
        // The number keys: the Skipper card with that number.
        if shortcut
            && !m.alt
            && let Some(n) = key.chars().next().and_then(|c| {
                "123456789".find(c).or_else(|| "!@#$%^&*(".find(c)).filter(|_| key.chars().count() == 1)
            })
        {
            self.pick_skipper(n + 1, cx);
            return true;
        }
        let action = if shortcut { Self::mission_action(key, m.alt) } else { None };
        let mods = Mods {
            ctrl: m.control || m.platform,
            shift: m.shift,
            alt: m.alt,
            meta: false,
        };
        // Shift can change a key's character and leave the Shift flag off.
        let name = if key == "=" && m.shift { "+" } else { key };
        if let Some(cmd) = layout::board_command(name, action, in_search, has_text, mods) {
            if self.mission_run(cmd, window, cx) {
                return true;
            }
            return !in_search;
        }
        if in_search {
            // The field takes what it types. A chord of the app does nothing here.
            return shortcut || m.control || m.platform;
        }
        // Type to search: the character goes at the end of the search, which takes the keys.
        let typed = e.keystroke.key_char.clone().unwrap_or_else(|| key.to_owned());
        if layout::types_into_search(&typed, mods) {
            let text = format!("{}{typed}", self.input_text(FIELD));
            self.input_open(FIELD, &text);
        }
        true
    }

    /// An action from a menu or the palette while the board is open.
    pub fn mission_app_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.mission.open {
            return false;
        }
        if key == "home" {
            self.mission_fit();
            return true;
        }
        let Some(action) = Self::mission_action(key, false) else {
            return false;
        };
        let cmd = layout::board_command("", Some(action), false, false, Mods::default());
        cmd.is_some_and(|c| self.mission_run(c, window, cx))
    }

    // ---- The pointer ----

    /// The pointer on the canvas, from the canvas's corner.
    fn canvas_point(&self, at: Point<Pixels>) -> (f32, f32) {
        let o = self.mission.canvas.get().origin;
        (f32::from(at.x - o.x), f32::from(at.y - o.y))
    }

    /// The card under a point of the canvas. A face is its card.
    fn card_at(&self, x: f32, y: f32) -> Option<String> {
        let m = &self.mission;
        let (wx, wy) = ((x - m.v.x) / m.v.z, (y - m.v.y) / m.v.z);
        let hit = |r: &layout::Rect| wx >= r.x && wx < r.x + r.w && wy >= r.y && wy < r.y + r.h;
        let p = &m.frame.placed;
        // An agent's terminal stands over a Skipper's lines.
        p.cards
            .iter()
            .rev()
            .find(|(id, r)| !p.faces.contains_key(id) && hit(r))
            .or_else(|| p.cards.iter().find(|(id, r)| p.faces.contains_key(id) && hit(r)))
            .map(|(id, _)| id.clone())
    }

    /// The cluster whose own name is under a point of the canvas.
    fn head_at(&self, x: f32, y: f32) -> Option<String> {
        let m = &self.mission;
        let (wx, wy) = ((x - m.v.x) / m.v.z, (y - m.v.y) / m.v.z);
        m.frame
            .heads
            .keys()
            .find(|key| {
                crew::head_box(&m.frame, key)
                    .is_some_and(|r| wx >= r.x && wx < r.x + r.w && wy >= r.y && wy < r.y + r.h)
            })
            .cloned()
    }

    pub fn mission_press(&mut self, at: Point<Pixels>) {
        let (x, y) = self.canvas_point(at);
        let head = self.head_at(x, y);
        self.mission.pan = Some(Pan {
            at,
            id: self.card_at(x, y),
            head,
            moved: false,
            vx: self.mission.v.x,
            vy: self.mission.v.y,
        });
    }

    pub fn mission_drag(&mut self, at: Point<Pixels>, pressed: bool, cx: &mut Context<Self>) {
        if !pressed {
            // A release outside the window ends the pan.
            self.mission.pan = None;
        }
        let Some(pan) = self.mission.pan.as_mut() else {
            // The pointer lights the card under it.
            let (x, y) = self.canvas_point(at);
            if let Some(id) = self.card_at(x, y)
                && Some(&id) != self.mission.lit.as_ref()
            {
                self.mission_light(Some(id), false, cx);
                cx.notify();
            }
            return;
        };
        let (dx, dy) = (f32::from(at.x - pan.at.x), f32::from(at.y - pan.at.y));
        if !pan.moved && dx.hypot(dy) < 4. {
            return;
        }
        pan.moved = true;
        let (vx, vy) = (pan.vx + dx, pan.vy + dy);
        self.mission.v.x = vx;
        self.mission.v.y = vy;
        self.mission_clamp();
        cx.notify();
    }

    pub fn mission_release(&mut self, cx: &mut Context<Self>) {
        let Some(pan) = self.mission.pan.take() else {
            return;
        };
        if pan.moved {
            return;
        }
        self.input_focus = None;
        // A cluster is no stop: its head lights its first card.
        if let Some(head) = pan.head {
            let m = &self.mission;
            let first = m.frame.placed.cluster(&head).and_then(|c| {
                layout::nav_nearest(&m.frame.placed.cards, (c.r.x, c.r.y), Some(c.r))
            });
            return self.mission_light(first, false, cx);
        }
        if let Some(id) = pan.id {
            self.mission_light(Some(id), false, cx);
            self.mission_go(false);
        }
    }

    /// The wheel pans. With Ctrl, it zooms at the pointer. Shift+wheel pans sideways.
    pub fn mission_wheel(&mut self, at: Point<Pixels>, dx: f32, dy: f32, m: Modifiers) {
        if m.control || m.platform {
            let p = self.canvas_point(at);
            self.mission_zoom((dy * 0.0015).exp(), Some(p));
        } else {
            let v = &mut self.mission.v;
            v.x += if m.shift { dy } else { dx };
            v.y += if m.shift { 0. } else { dy };
            self.mission_clamp();
        }
    }
}
