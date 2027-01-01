//! Mission control: the crew as a picture over the whole window, as
//! `workspace/missionControl.ts` of the desktop app has it. Admiral stands
//! on top, a column for each Skipper, its agents under it as little
//! terminals. A fleet is one ground behind its columns. The lines come from
//! the crew and from the ledger: Admiral to a Skipper (a hand-off), a
//! Skipper to a pane (a task). A line takes its child's state color; what
//! needs you is amber and what failed is red, up to Admiral.
//!
//! Crew | Recorder | Schedules at the right of the search: Crew is this picture; the
//! Recorder (`mission/recorder.rs`) puts one lane for each session on a
//! time axis. Schedules lists work across Hosts. The focus mode key cycles
//! the views. GPUI remembers Schedules locally. Crew and Recorder use the client config.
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
//!
//! Each connected Host has one block, one under the other, and they share
//! the height. With more than one Host, or while the one Host is not up, a
//! block has a frame and a head. Each Host keeps its own graph in its own
//! `Mission`; the shown Host's `Mission` holds the board: the blocks and
//! every card by Host and session, so two Hosts can have the same session id.
use crate::i18n;
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::{SystemTime, UNIX_EPOCH},
};

use gpui::{Bounds, Context, KeyDownEvent, Modifiers, Pixels, Point, Window};
use skiff_client::ledger::{self, Row};
use skiff_core::project::Project;
use skiff_core::session::{Role, SessionInfo, SessionState};

use self::{
    layout::{BoardCommand, Dir, GFleet, GPlan, GProject, Graph, Mods, Placed, Pt, Rect, View},
};
use crate::{Keys, Workspace};

mod crew;
mod grid;
mod lanes;
mod layout;
mod recorder;
mod schedules;
pub use schedules::SchedulePick;

/// The search field's name among the window's fields.
pub const FIELD: &str = "mission.search";
// The shared client config can only store Crew and Recorder.
const SCHEDULES_VIEW: &str = "skiff.mission.schedules";
/// The key of the Other cluster: the sessions in no project.
const OTHER: &str = "project:\0other";
/// The screen lines the panel reads.
const ROWS: u16 = 12;
/// A Host block's head, the space around its graph, and between two blocks.
pub const HOST_HEAD: f32 = 40.;
pub const HOST_PAD: f32 = 12.;
pub const HOST_GAP: f32 = 20.;

/// A card's key on the board: its Host and its session.
pub fn card_key(host: &Option<String>, id: &str) -> String {
    format!("{}\u{1}{id}", host.as_deref().unwrap_or_default())
}

/// The Host and the session of a card's key. `None` for the Host: this computer.
pub fn key_parts(key: &str) -> Option<(Option<String>, &str)> {
    let (host, id) = key.split_once('\u{1}')?;
    Some(((!host.is_empty()).then(|| host.to_owned()), id))
}

/// Shares the height among the Hosts' boards: each gets its least, then the
/// first ones open up. The rest goes to the last.
fn share_height(wants: &[(f32, f32)], room: f32) -> Vec<f32> {
    let mut extra = (room - wants.iter().map(|w| w.1).sum::<f32>()).max(0.);
    let last = wants.len().saturating_sub(1);
    wants
        .iter()
        .enumerate()
        .map(|(i, (open, least))| {
            let more = if i == last { extra } else { extra.min((open - least).max(0.)) };
            extra -= more;
            least + more
        })
        .collect()
}

/// The view on the board.
#[derive(Clone, Copy, PartialEq)]
pub enum Which {
    Crew,
    Recorder,
    Schedules,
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
    /// Hover tooltip of watched task names when `state.key == "watching"`.
    pub watched_tip: Option<String>,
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
    geometry: Option<Geometry>,
    pub placed: Placed,
    pub tiles: HashMap<String, Tile>,
    pub faces: HashMap<String, Face>,
    pub heads: HashMap<String, Head>,
    /// The projects with nothing, as the strip holds them.
    pub quiet: Vec<QuietItem>,
    pub links: Vec<Link>,
    /// The Skippers the number keys pick, in order.
    pub numbered: Vec<String>,
    /// The numbers the Hosts before this one took.
    pub offset: usize,
}

/// Inputs to the pure grid functions. Text, actions and face motion stay live.
struct Geometry {
    plan: grid::Plan,
    sizes: grid::Sizes,
    /// Set only while the last placement still matches the plan and sizes.
    room: Option<f32>,
    wants: (f32, f32),
}

impl Geometry {
    fn prepare(
        previous: Option<Self>,
        last: &Model,
        m: &Model,
        width: f32,
        measure: impl FnOnce(&grid::Plan) -> grid::Sizes,
    ) -> Self {
        let (plan, sizes) = if let Some(g) = previous
            && g.plan.width == width
            && last.g == m.g
            && last.strs == m.strs
        {
            let sizes = measure(&g.plan);
            if sizes == g.sizes {
                return g;
            }
            (g.plan, sizes)
        } else {
            let ties: Vec<_> = m.strs.iter().map(|(a, b, _)| (a.clone(), b.clone())).collect();
            let plan = grid::plan_graph(&m.g, width, &ties);
            let sizes = measure(&plan);
            (plan, sizes)
        };
        let wants = grid::heights(&plan, &sizes);
        Self { plan, sizes, wants, room: None }
    }

    fn place(&mut self, room: f32, previous: &mut Placed) -> Placed {
        let room = room.floor();
        if self.room.replace(room) == Some(room) {
            std::mem::take(previous)
        } else {
            grid::layout_graph(&self.plan, &self.sizes, room)
        }
    }
}

/// One Host's block on the board.
pub struct Block {
    /// The Host, by id. `None`: this computer.
    pub host: Option<String>,
    /// Its connection. `None`: no connection was accepted yet.
    pub route: Option<u64>,
    pub up: bool,
    pub name: String,
    /// Its connection's state, while it is not up.
    pub status: String,
    /// The sessions that wait there.
    pub waits: usize,
    /// The block on the canvas, and from its corner to its graph.
    pub rect: Rect,
    pub dx: f32,
    pub dy: f32,
}

/// The board over all Hosts, in canvas coordinates. A Host's graph stays in
/// the Host's own coordinates: only the moves, the pointer and Fit use these.
#[derive(Default)]
pub struct Board {
    pub blocks: Vec<Block>,
    /// The blocks have frames and heads.
    pub framed: bool,
    /// Every card of each Host that is up, by its key, in board order.
    pub cards: Vec<(String, Rect)>,
    /// The cards that are Admiral's or a Skipper's lines.
    pub faces: HashSet<String>,
    /// Each column's own name and its column.
    pub heads: Vec<(Rect, Rect)>,
    /// The cards that wait, with their names, in board order.
    pub waiting: Vec<(String, String)>,
    /// The Skippers the number keys pick, in order.
    pub numbered: Vec<String>,
    pub w: f32,
    pub h: f32,
    /// The canvas, as the board was laid out for it.
    pub size: (f32, f32),
    /// The lit card, by its key.
    pub lit: Option<String>,
    /// The block whose panel shows.
    pub panel: Option<usize>,
}

impl Board {
    pub fn card(&self, key: &str) -> Option<Rect> {
        self.cards.iter().find(|(k, _)| k == key).map(|(_, r)| *r)
    }

    /// The connection of a card's Host, while that Host is up.
    fn route_of(&self, key: &str) -> Option<(u64, String)> {
        let (host, id) = key_parts(key)?;
        let block = self.blocks.iter().find(|b| b.host == host && b.up)?;
        Some((block.route?, id.to_owned()))
    }
}

/// A Host's graph, filled and measured, before the board gives it a height.
struct Prep {
    m: Model,
    geometry: Geometry,
    frame: Frame,
    waits: usize,
}

/// What a placed graph gives the board, in the Host's coordinates.
#[derive(Default)]
struct Stand {
    w: f32,
    h: f32,
    cards: Vec<(String, Rect)>,
    faces: Vec<String>,
    heads: Vec<(Rect, Rect)>,
    waiting: Vec<(String, String)>,
    numbered: Vec<String>,
}

/// A press on the canvas: where it began, what was under it, and the view then.
#[derive(Clone)]
pub struct Pan {
    at: Point<Pixels>,
    /// The card or face under the pointer, for the click.
    id: Option<String>,
    /// The column whose head is under the pointer.
    head: Option<Rect>,
    moved: bool,
    vx: f32,
    vy: f32,
}

pub struct Mission {
    pub open: bool,
    which: Which,
    /// This Host's lit card. The board sets it from its own lit card.
    lit: Option<String>,
    /// The board over all Hosts. Only the shown Host's is in use.
    pub board: Board,
    /// The panel's fold was read for this Host.
    kept: bool,
    v: View,
    /// The board just opened: the view starts at full size, from the top.
    fresh: bool,
    panel_open: bool,
    task_scroll: gpui::ScrollHandle,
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
    /// The completion owns the marker until it runs or the Host drops it.
    reading: std::rc::Weak<()>,
    timer: Option<gpui::Task<()>>,
    /// The pane the board maximized: when its maximize ends, the board opens again.
    max_return: Option<String>,
    schedules: schedules::Board,
    rec: recorder::Recorder,
}

impl Mission {
    pub fn new() -> Self {
        let stored = skiff_core::config::client::load()
            .ok()
            .and_then(|c| c.appearance.mission_view);
        Self {
            open: false,
            which: if crate::store::get(SCHEDULES_VIEW).as_deref() == Some("1")
                || stored.as_deref() == Some("schedules")
            {
                Which::Schedules
            } else if stored.as_deref() == Some("recorder") {
                Which::Recorder
            } else {
                Which::Crew
            },
            lit: None,
            board: Board::default(),
            kept: false,
            v: View { x: 0., y: 0., z: 1. },
            fresh: false,
            task_scroll: gpui::ScrollHandle::new(),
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
            reading: Default::default(),
            timer: None,
            max_return: None,
            schedules: Default::default(),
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
        i18n::clock12(tm.tm_hour, tm.tm_min)
    } else {
        format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
    }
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
        (_, 0) => i18n::tn("status.children", kids.len(), &[]),
        (_, n) => i18n::tn("status.childrenWaiting", n as usize, &[]),
    }
}

/// `waiting_cause` in plain words. A cause this client does not know shows no detail.
fn cause(s: &SessionInfo) -> &'static str {
    if s.state != SessionState::Waiting {
        return "";
    }
    match s.waiting_cause.as_deref() {
        Some("bell") => i18n::tr("mission.win.cause.bell"),
        Some("prompt") => i18n::tr("mission.win.cause.prompt"),
        Some("title") => i18n::tr("mission.win.cause.title"),
        Some("report") => i18n::tr("mission.win.cause.report"),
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

#[derive(Default, Clone, Copy)]
pub(crate) struct Counts {
    pub waiting: usize,
    pub unread: usize,
    pub working: usize,
}

impl Workspace {
    // ---- Time in state ----

    /// Count the bars' badges while observing transitions, even on a closed board.
    fn mission_track(&mut self) -> Counts {
        let mut counts = Counts::default();
        let now = now_ms();
        let m = &mut self.mission;
        for screen in &self.screens {
            let s = &screen.info;
            match s.state {
                SessionState::Waiting => counts.waiting += 1,
                SessionState::Idle if s.unread => counts.unread += 1,
                SessionState::Working => counts.working += 1,
                _ => {}
            }
            match m.seen.get_mut(&s.id) {
                Some(was) if *was != s.state => {
                    *was = s.state;
                    m.since.insert(s.id.clone(), now);
                }
                None => {
                    m.seen.insert(s.id.clone(), s.state);
                }
                _ => {}
            }
        }
        if m.seen.len() > self.screens.len() {
            let live: HashSet<&str> = self.screens.iter().map(|s| s.info.id.as_str()).collect();
            m.seen.retain(|id, _| live.contains(id.as_str()));
            m.since.retain(|id, _| live.contains(id.as_str()));
        }
        counts
    }

    /// How long the session is in its state. "": the client did not see the change.
    fn since_text(&self, s: &SessionInfo, now: u64) -> String {
        // Returning to a shell prompt sends State before SessionUpdated.
        // Tauri's upsert sees no change there, so it starts no timer.
        if s.role == Role::Shell && s.state == SessionState::Idle && !failed(s) {
            return String::new();
        }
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

    /// Place each card once. The last bucket is Other.
    fn mission_sessions(&self) -> Vec<Vec<usize>> {
        let other = self.projects.len();
        let mut lists = vec![Vec::new(); other + 1];
        for (i, s) in self.screens.iter().enumerate() {
            if s.info.coordinator || s.info.skipper.is_some() {
                continue;
            }
            let (project, tree) = self.session_place(&s.info)
                .map_or((other, 0), |p| (p.project, p.worktree));
            lists[project].push((tree, i));
        }
        lists.into_iter().map(|mut list| {
            list.sort_by(|a, b| {
                let (x, y) = (&self.screens[a.1].info, &self.screens[b.1].info);
                a.0.cmp(&b.0)
                    .then(x.started_at.cmp(&y.started_at))
                    .then_with(|| x.id.cmp(&y.id))
            });
            list.into_iter().map(|(_, i)| i).collect()
        }).collect()
    }

    /// What the search matches: project, agent, title, task and state. Other: its folder.
    fn match_text(&self, s: &SessionInfo, project: Option<usize>, row: Option<&Row>) -> String {
        let place = match project {
            Some(p) => self.projects[p].name.clone(),
            None => format!("{} other {}", i18n::tr("sidebar.otherWhere"), s.cwd.display()),
        };
        format!(
            "{place} {} {} {} {} {:?}",
            crate::icons::agent_kind(s),
            self.card_name(s),
            row.map(Self::row_title).unwrap_or_default(),
            i18n::state_word(s.state),
            s.state,
        )
    }

    /// `multi`: more than one Host shows. A workspace's choice of projects
    /// is not in use then, and the search also matches the Host's name.
    fn model(&self, multi: bool) -> Model {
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
        let prefix = match (multi, self.hosts.shown.as_deref()) {
            (false, _) => String::new(),
            (true, Some(id)) => format!("{}:", self.host_label(Some(id))),
            (true, None) if self.host.is_empty() => format!("{}:", self.local_host_name()),
            (true, None) => format!("{}:", self.host),
        };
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
        let sessions = self.mission_sessions();
        let mut cluster = |m: &mut Model, project: Option<usize>, skipper: Option<(String, usize)>| {
            let key = match project {
                Some(p) => format!("project:{}", self.projects[p].name),
                None => OTHER.to_owned(),
            };
            // The cards in tree order: the board mirrors the sidebar.
            let list = &sessions[project.unwrap_or(self.projects.len())];
            let ids: Vec<String> = list.iter().map(|&i| self.screens[i].info.id.clone()).collect();
            m.projects.insert(key.clone(), project);
            m.members.insert(key.clone(), ids.clone());
            for &i in list {
                let s = &self.screens[i].info;
                m.sess.insert(s.id.clone(), i);
                if let Some(found) = &mut found {
                    let row = m.rows.get(&s.id).map(|&r| &m.ledger[r]);
                    if matches(&q, &format!("{prefix}{}", self.match_text(s, project, row))) {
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
        let mut sections = self.project_sections(multi).into_iter();
        let loose = sections.next().map(|(_, projects)| projects).unwrap_or_default();
        let mut g = Graph {
            admiral: admiral.map(|a| self.screens[a].info.id.clone()),
            ..Graph::default()
        };
        for (fleet, projects) in sections {
            let Some(fleet) = fleet else { continue };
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
        if !sessions[self.projects.len()].is_empty() {
            let c = cluster(&mut m, None, None);
            g.projects.push(c);
        }
        if let Some(found) = &mut found {
            for (id, &i) in &m.sess {
                let s = &self.screens[i].info;
                if (s.coordinator || s.skipper.is_some())
                    && matches(&q, &format!("{prefix}{} {} {:?}", self.card_name(s), i18n::state_word(s.state), s.state))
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
            Kind::Waiting => ("needs", i18n::tr("skippers.wordNeeds")),
            Kind::Failed => ("failed", i18n::tr("mission.failed")),
            Kind::Working => ("working", i18n::tr("skippers.wordWorking")),
            Kind::Quiet if s.state == SessionState::Done => ("done-exited", i18n::tr("mission.exited")),
            Kind::Quiet if s.unread => ("done", i18n::tr("skippers.wordDone")),
            Kind::Quiet if s.role == Role::Shell => ("idle", i18n::tr("mission.atPrompt")),
            Kind::Quiet => ("idle", i18n::tr("skippers.wordIdle")),
        }
    }

    /// A Skipper's watcher failed, as its tree row shows it in red: a
    /// registered watcher failed to deliver or read, or Admiral has had no watcher
    /// for the tree's 5 s of grace.
    fn watch_failed(&self, s: &SessionInfo) -> bool {
        if s.state == SessionState::Done {
            return false;
        }
        match &s.watch {
            Some(w) => crate::side::watcher_error(w),
            None => {
                s.coordinator
                    && self.admiral_seen.as_ref().is_some_and(|(id, seen)| {
                        *id == s.id && seen.elapsed() >= std::time::Duration::from_secs(5)
                    })
            }
        }
    }

    /// A Skipper's state word, as the Skippers list has it. The most urgent
    /// wins: Needs you, Watcher failed, Working, Watching N, Done, Idle,
    /// Agent exited. Watching N: its watcher runs, it is idle, and N of
    /// its ledger tasks are sent or pending. `owner`: `grand`, or its scope.
    pub(crate) fn skipper_word(&self, s: &SessionInfo, owner: &str) -> (&'static str, String, Option<String>) {
        let exited = s.state == SessionState::Done || s.agent_exit.is_some();
        if s.state != SessionState::Waiting && let Some(word) = crate::side::overdue_word(s) {
            return ("watching", word, None);
        }
        let watching = self.watching_status(s, owner);
        match (s.state, watching) {
            (SessionState::Waiting, _) => ("needs", i18n::tr("skippers.wordNeeds").into(), None),
            _ if self.watch_failed(s) => ("watch-failed", i18n::tr("skippers.wordWatchFailed").into(), None),
            (SessionState::Working, _) => ("working", i18n::tr("skippers.wordWorking").into(), None),
            (_, Some((word, tip))) => ("watching", word, Some(tip)),
            _ if s.unread => ("done", i18n::tr("skippers.wordDone").into(), None),
            _ if !exited => ("idle", i18n::tr("skippers.wordIdle").into(), None),
            _ => ("exited", i18n::tr("skippers.wordExited").into(), None),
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
                .or(code.map(|c| i18n::arg("mission.exitedWith", "code", &c)))
                .unwrap_or(task),
            _ if !note.is_empty() => note,
            _ if !task.is_empty() => task,
            _ if s.role == Role::Shell => s.foreground_program.clone().unwrap_or_default(),
            _ => String::new(),
        };
        if text == name { String::new() } else { text }
    }

    /// Tauri's accent(): only a configured color needs a contrast adjustment.
    /// The theme already supplies a readable project default.
    fn mission_project_color(&self, project: Option<&Project>) -> u32 {
        project
            .and_then(|p| p.color.as_deref())
            .and_then(crate::theme::hex)
            .map_or(self.tokens.project_default, |color| self.tokens.ink(color))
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
            pc: self.mission_project_color(project),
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
                i18n::tn("mission.win.handoffs", handoffs.len(), &[])
            } else {
                String::new()
            },
            if tasks.is_empty() { String::new() } else { i18n::tn("mission.win.tasks", tasks.len(), &[]) },
            if waits > 0 { i18n::tn("mission.win.waiting", waits as usize, &[]) } else { String::new() },
        ];
        let (key, word, watched_tip) = self.skipper_word(s, owner);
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
                word,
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
            watched_tip,
            scope,
            work,
            ask: asks,
        }
    }

    /// The fleet and project Skippers with a number key, in the Skippers
    /// list's order: the stored scopes, then the rest in tree order. Admiral
    /// has no number. `most`: the numbers the Hosts before this one left.
    fn numbered_skippers(&self, most: usize) -> Vec<String> {
        let mut rows: Vec<(String, usize)> = Vec::new();
        for (fleet, projects) in self.tree_sections() {
            if let Some(f) = fleet {
                let scope = format!("fleet:{f}");
                if let Some(i) = self.skipper_of(&scope) {
                    rows.push((scope, i));
                }
            }
            for p in projects {
                let name = &self.projects[p].name;
                if let Some(i) = self.skipper_of(name) {
                    rows.push((name.clone(), i));
                }
            }
        }
        let mut out: Vec<usize> = Vec::new();
        for scope in &self.skippers_order {
            if let Some(k) = rows.iter().position(|(s, _)| s == scope) {
                out.push(rows.remove(k).1);
            }
        }
        out.extend(rows.into_iter().map(|r| r.1));
        out.into_iter()
            .take(most.min(9))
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
        let bar = self.menu_bar_height();
        let foot = if self.modes_on() { 0. } else { 32. };
        let panel = crew::PANEL_HEAD * self.font_px / crate::screen::FONT_SIZE
            + if self.mission.panel_open { crew::PANEL_BODY } else { 0. };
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

    /// The Hosts of the board, in Host order, with their heads. No graph yet.
    fn mission_hosts(&self) -> Vec<Block> {
        self.endpoints()
            .into_iter()
            .map(|host| {
                let name = self.host_label(host.as_deref());
                let up = self.hosts.up(host.as_deref());
                let status = match self.hosts.attempt_to(host.as_deref()).map(|a| a.phase) {
                    Some(crate::hosts::Phase::Failed) => i18n::tr("hosts.needsAttention").to_owned(),
                    Some(crate::hosts::Phase::Connecting) => i18n::arg("connect.connecting", "host", &name),
                    None if !up => i18n::tr("hosts.needsAttention").to_owned(),
                    None => String::new(),
                };
                Block {
                    route: self.host_route(&host),
                    up: up && status.is_empty(),
                    host,
                    name,
                    status,
                    waits: 0,
                    rect: Rect::default(),
                    dx: 0.,
                    dy: 0.,
                }
            })
            .collect()
    }

    /// The status bar counts this Host even offline. The top bar counts live
    /// Hosts only. Navigation still uses attention() for its ordered targets.
    pub(crate) fn session_counts(&mut self) -> (Counts, Counts) {
        let local = self.mission_track();
        let mut total = Counts::default();
        for host in self.endpoints() {
            let Some(route) = self.host_route(&host) else {
                continue;
            };
            self.with_host(route, |this| {
                let counts = if this.hosts.background {
                    // A board left open when another Host took the window closes.
                    if this.mission.open {
                        this.mission.open = false;
                        this.mission.timer = None;
                        this.mission.reading = Default::default();
                        this.mission.pan = None;
                    }
                    this.mission_track()
                } else {
                    local
                };
                if !this.hosts.down {
                    total.waiting += counts.waiting;
                    total.unread += counts.unread;
                }
            });
        }
        (local, total)
    }

    /// The Skippers the number keys pick over all Hosts that are up, by card key.
    pub(super) fn board_numbers(&mut self, blocks: &[Block]) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for b in blocks.iter().filter(|b| b.up) {
            let Some(route) = b.route else { continue };
            let most = 9usize.saturating_sub(out.len());
            let ids = self
                .with_host(route, |this| this.numbered_skippers(most))
                .unwrap_or_default();
            out.extend(ids.iter().map(|id| card_key(&b.host, id)));
        }
        out
    }

    /// In a Host's context: its graph, filled and measured at `width` px.
    /// `offset`: the numbers the Hosts before it took.
    fn crew_prepare(&mut self, width: f32, offset: usize, multi: bool, now: u64, window: &Window) -> Prep {
        let m = self.model(multi);
        let previous = self.mission.frame.geometry.take();
        let mut frame = Frame {
            numbered: self.numbered_skippers(9usize.saturating_sub(offset)),
            offset,
            ..Frame::default()
        };
        let geometry = Geometry::prepare(previous, &self.mission.frame.m, &m, width, |plan| {
            self.measure(&m, plan, &mut frame, now, window)
        });
        let waits = self
            .screens
            .iter()
            .filter(|s| s.info.state == SessionState::Waiting)
            .count();
        Prep { m, geometry, frame, waits }
    }

    /// In a Host's context: puts the prepared graph in `room` px of height.
    fn crew_place(&mut self, prep: Prep, room: f32) -> Stand {
        let Prep { m, mut geometry, mut frame, .. } = prep;
        let placed = geometry.place(room, &mut self.mission.frame.placed);
        self.place_heads(&m, &geometry.sizes, &placed, &mut frame);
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
        let waiting: Vec<(String, String)> = placed
            .cards
            .iter()
            .filter_map(|(id, _)| {
                let s = &self.screens[*m.sess.get(id)?].info;
                (s.state == SessionState::Waiting).then(|| (id.clone(), self.card_name(s)))
            })
            .collect();
        frame.geometry = Some(geometry);
        frame.m = m;
        frame.placed = placed;
        let heads = frame
            .heads
            .keys()
            .filter_map(|key| Some((crew::head_box(&frame, key)?, frame.placed.cluster(key)?.r)))
            .collect();
        let stand = Stand {
            w: frame.placed.w,
            h: frame.placed.h,
            cards: frame.placed.cards.clone(),
            faces: frame.placed.faces.keys().cloned().collect(),
            heads,
            waiting,
            numbered: frame.numbered.clone(),
        };
        self.mission.frame = frame;
        stand
    }

    /// In a Host's context: the board's lit card when it is this Host's, and
    /// its screen. `fresh`: the board just opened.
    fn crew_lit(&mut self, lit: Option<String>, fresh: bool, cx: &mut Context<Self>) {
        let m = &mut self.mission;
        // The panel's fold persists on this computer, per Host.
        if !m.kept {
            m.kept = true;
            if let Some(id) = &self.hosts.shown {
                m.panel_open =
                    crate::store::get(&format!("skiff.mission.panel.{id}")).as_deref() != Some("0");
            }
        }
        if fresh {
            m.screen_for = None;
        }
        m.lit = lit;
        if m.screen_for != m.lit {
            m.task_scroll = gpui::ScrollHandle::new();
            m.screen_for = m.lit.clone();
            m.screen = Ok(Vec::new());
            self.mission_read(cx);
        }
    }

    /// Each frame. The board follows the Hosts, their sessions, their ledgers and its size.
    pub fn mission_settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A pane the board maximized shows its panes again: the board comes back.
        if let Some(id) = self.mission.max_return.as_ref() {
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
        if self.mission.which == Which::Schedules {
            return self.settle_schedules();
        }
        if self.mission.which == Which::Recorder {
            return self.recorder_settle(window, cx);
        }
        let window: &Window = window;
        let (cw, ch) = self.canvas_size(window);
        let now = now_ms();
        let mut blocks = self.mission_hosts();
        let multi = blocks.len() > 1;
        let framed = multi || blocks.first().is_some_and(|b| !b.up);
        let chrome = if framed { 2. * HOST_PAD } else { 0. };
        let width = (cw.floor() - 2. * chrome).max(320.);

        // Each Host fills and measures its graph. The numbers count on over the Hosts that are up.
        let mut preps: Vec<Option<Prep>> = Vec::new();
        let mut offset = 0;
        for b in &mut blocks {
            let prep = b.route.and_then(|route| {
                self.with_host(route, |this| this.crew_prepare(width, offset, multi, now, window))
            });
            if let Some(p) = &prep {
                b.waits = p.waits;
                if b.up {
                    offset += p.frame.numbered.len();
                }
            }
            preps.push(prep);
        }

        // The Hosts share the height, less their frames and heads.
        let n = blocks.len() as f32;
        let frames = if framed {
            2. * HOST_PAD + n * (HOST_HEAD + HOST_PAD) + (n - 1.) * HOST_GAP
        } else {
            0.
        };
        let wants: Vec<(f32, f32)> = preps
            .iter()
            .map(|p| p.as_ref().map_or((0., 0.), |p| p.geometry.wants))
            .collect();
        let rooms = share_height(&wants, ch.floor() - frames);
        let mut stands: Vec<Stand> = Vec::new();
        for ((b, prep), room) in blocks.iter().zip(preps).zip(&rooms) {
            let stand = match (b.route, prep) {
                (Some(route), Some(prep)) => self.with_host(route, |this| this.crew_place(prep, *room)),
                _ => None,
            };
            stands.push(stand.unwrap_or(Stand {
                w: width,
                h: room.max(0.),
                ..Stand::default()
            }));
        }

        // The blocks, one under the other, and every card on the canvas.
        let was = &self.mission.board;
        let old = was.lit.as_deref().and_then(|l| was.card(l)).map(|r| r.mid());
        let mut board = Board {
            framed,
            size: (cw, ch),
            lit: was.lit.clone(),
            ..Board::default()
        };
        let mut y = HOST_PAD;
        let mut with_cards: Vec<usize> = Vec::new();
        for (i, (b, s)) in blocks.iter_mut().zip(&stands).enumerate() {
            if framed {
                b.rect = Rect {
                    x: HOST_PAD,
                    y,
                    w: s.w + 2. * HOST_PAD,
                    h: HOST_HEAD + s.h.max(HOST_HEAD) + HOST_PAD,
                };
                (b.dx, b.dy) = (HOST_PAD, HOST_HEAD);
                y += b.rect.h + HOST_GAP;
            } else {
                b.rect = Rect { x: 0., y: 0., w: s.w, h: s.h };
            }
            let pad = if framed { HOST_PAD } else { 0. };
            board.w = b.rect.x + b.rect.w + pad;
            board.h = b.rect.y + b.rect.h + pad;
            if !b.up {
                continue;
            }
            let (ox, oy) = (b.rect.x + b.dx, b.rect.y + b.dy);
            let moved = |r: &Rect| Rect { x: r.x + ox, y: r.y + oy, ..*r };
            if !s.cards.is_empty() {
                with_cards.push(i);
            }
            board.cards.extend(s.cards.iter().map(|(id, r)| (card_key(&b.host, id), moved(r))));
            board.faces.extend(s.faces.iter().map(|id| card_key(&b.host, id)));
            board.heads.extend(s.heads.iter().map(|(h, c)| (moved(h), moved(c))));
            board.waiting.extend(s.waiting.iter().map(|(id, name)| (card_key(&b.host, id), name.clone())));
            board.numbered.extend(s.numbered.iter().map(|id| card_key(&b.host, id)));
        }
        // The light stays on a card of the board.
        if !board.lit.as_deref().is_some_and(|l| board.card(l).is_some()) {
            board.lit = layout::nav_nearest(&board.cards, old.unwrap_or((0., 0.)), None);
        }
        // The panel is the lit card's Host's, else the first Host with cards.
        let lit_host = board.lit.as_deref().and_then(key_parts).map(|(host, _)| host);
        board.panel = with_cards
            .iter()
            .copied()
            .find(|&i| Some(&blocks[i].host) == lit_host.as_ref())
            .or(with_cards.first().copied())
            .or((!blocks.is_empty()).then_some(0));
        let fresh = self.mission.fresh;
        for b in &blocks {
            let Some(route) = b.route else { continue };
            let lit = board
                .lit
                .as_deref()
                .and_then(key_parts)
                .filter(|(host, _)| b.up && *host == b.host)
                .map(|(_, id)| id.to_owned());
            self.with_host(route, |this| this.crew_lit(lit, fresh, cx));
        }
        board.blocks = blocks;
        let mi = &mut self.mission;
        if mi.fresh {
            mi.fresh = false;
            mi.v = View { x: 0., y: 0., z: 1. };
        }
        mi.v = layout::clamp_view(mi.v, board.w, board.h, cw, ch);
        mi.board = board;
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
        self.ctx = None;
        self.bar = None;
        if self.palette.is_some() {
            self.toggle_palette();
        }
        self.close_find();
        let focus = self.active.as_ref().map(|id| card_key(&self.hosts.shown, id));
        let m = &mut self.mission;
        m.open = true;
        m.fresh = true;
        m.back = (self.keys.clone(), self.current.clone());
        m.board = Board {
            lit: focus.clone(),
            ..Board::default()
        };
        m.lit = None;
        m.screen_for = None;
        m.pan = None;
        m.line = None;
        m.rec.opened(focus);
        if m.which == Which::Schedules {
            self.enter_schedules(cx);
        }
        // The search stays until Esc clears it, so a close and an open keep it.
        let text = self.input_text(FIELD).to_owned();
        self.input_set(FIELD, &text, false);
        // The timer belongs to this Host's board, even during a Host switch.
        let host = self.hosts.shown.clone();
        self.mission.timer = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(1))
                    .await;
                let tick = this.update(cx, |view, cx| {
                    if view.hosts.shown == host && view.mission.open {
                        view.board_read(cx);
                        cx.notify();
                    }
                });
                if tick.is_err() {
                    break;
                }
            }
        }));
    }

    /// `go`: the session to show. `max`: maximize its pane. Without `go`,
    /// back to the panes as they were, with the keys where they were.
    pub fn close_mission(&mut self, go: Option<String>, max: bool) {
        if !self.mission.open {
            return;
        }
        self.mission.open = false;
        self.mission.timer = None;
        self.mission.pan = None;
        self.mission.reading = Default::default();
        if self.input_focus.as_deref() == Some(FIELD) {
            self.input_focus = None;
        }
        match go {
            Some(id) if self.find(&id).is_some() => self.mission_show(id, max),
            _ => {
                let (keys, current) = self.mission.back.clone();
                self.keys = keys;
                if current.is_some() {
                    self.current = current;
                }
            }
        }
    }

    /// Shows a session of the shown Host, as the closing board goes to it.
    fn mission_show(&mut self, id: String, max: bool) {
        if self.find(&id).is_none() {
            return;
        }
        self.show_session(&id);
        self.keys = Keys::Terminal;
        if max && self.maximized.is_none() {
            self.toggle_maximize();
            if self.maximized.is_some() {
                self.mission.max_return = Some(id);
            }
        }
    }

    /// Closes Mission Control and reveals the matching watched Tasks for `(route, scope)`.
    pub(super) fn mission_reveal_watched(
        &mut self,
        route: u64,
        scope: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let host = if route == self.hosts.generation {
            self.hosts.shown.clone()
        } else {
            let Some(host) = self
                .mission
                .board
                .blocks
                .iter()
                .find(|b| b.route == Some(route))
                .map(|b| b.host.clone())
            else {
                return;
            };
            host
        };
        self.close_mission(None, false);
        self.reveal_watched_tasks(host, scope, cx);
    }

    /// To a session of the Host with connection `route`. Another Host than
    /// the shown one takes the window first, with its section open.
    pub(super) fn mission_to(&mut self, route: u64, id: String, max: bool) {
        if route == self.hosts.generation {
            if self.find(&id).is_some() {
                self.close_mission(Some(id), max);
            }
            return;
        }
        // The connection is live, and the session is on that Host now.
        let there = self.with_host(route, |this| !this.hosts.down && this.find(&id).is_some());
        if there != Some(true) {
            return;
        }
        let host = self
            .mission
            .board
            .blocks
            .iter()
            .find(|b| b.route == Some(route))
            .map(|b| b.host.clone());
        self.close_mission(None, false);
        if let Some(host) = host {
            self.hosts.folded.remove(&host);
        }
        if self.focus_route(route) {
            self.mission_show(id, max);
        }
    }

    /// Changes the board view. `store`: a change by the person, kept in the config.
    fn set_mission_view(&mut self, which: Which, store: bool, cx: &mut Context<Self>) {
        if self.mission.which == Which::Schedules && which != Which::Schedules {
            if self.ledger.editor.making() {
                return;
            }
            self.park_schedule();
        }
        if store && (which == Which::Schedules || which != self.mission.which) {
            crate::store::queue(
                SCHEDULES_VIEW.into(),
                (which == Which::Schedules).then(|| "1".to_owned()),
            );
        }
        if store && which != Which::Schedules && which != self.mission.which {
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
            let lit = self.mission.board.lit.clone();
            if which == Which::Schedules {
                if self.mission.open {
                    self.enter_schedules(cx);
                }
            } else {
                self.mission.rec.opened(lit);
            }
        }
    }

    // ---- The panel's screen ----

    /// Reads the lit card's screen on its Host. One read a second, for that card only.
    fn board_read(&mut self, cx: &mut Context<Self>) {
        if !self.mission.open || self.mission.which != Which::Crew {
            return;
        }
        let board = &self.mission.board;
        let Some((route, _)) = board.lit.as_deref().and_then(|l| board.route_of(l)) else {
            return;
        };
        self.with_host(route, |this| this.mission_read(cx));
    }

    /// In a Host's context: reads the screen of this Host's lit card.
    fn mission_read(&mut self, cx: &mut Context<Self>) {
        let m = &mut self.mission;
        if m.reading.upgrade().is_some() || !m.panel_open {
            return;
        }
        let Some(id) = m.screen_for.clone().filter(|id| m.frame.m.sess.contains_key(id) || m.frame.m.sess.is_empty()) else {
            return;
        };
        let request = Rc::new(());
        m.reading = Rc::downgrade(&request);
        let session = id.clone();
        self.bg_client(
            cx,
            move |client| async move {
                client.screen(&session, ROWS).await.map_err(|e| e.to_string())
            },
            move |this, lines, _| {
                let m = &mut this.mission;
                if !m.reading.ptr_eq(&Rc::downgrade(&request))
                    || m.screen_for.as_deref() != Some(id.as_str())
                {
                    return;
                }
                m.screen = lines.map_err(|e| {
                    // An older skiffd does not know the request.
                    if e.contains("unknown variant") || e.contains("bad request") {
                        i18n::tr("mission.updateDaemon").to_owned()
                    } else {
                        e
                    }
                });
            },
        );
    }

    /// Folds or opens the panel of the Host whose panel shows.
    pub(super) fn toggle_mission_panel(&mut self, cx: &mut Context<Self>) {
        let board = &self.mission.board;
        let route = board.panel.and_then(|i| board.blocks.get(i)).and_then(|b| b.route);
        match route {
            Some(route) => {
                self.with_host(route, |this| this.toggle_host_panel(cx));
            }
            None => self.toggle_host_panel(cx),
        }
    }

    /// In a Host's context: its panel's fold, kept on this computer for that Host.
    fn toggle_host_panel(&mut self, cx: &mut Context<Self>) {
        let key = match &self.hosts.shown {
            Some(id) => format!("skiff.mission.panel.{id}"),
            None => "skiff.mission.panel".to_owned(),
        };
        let m = &mut self.mission;
        m.panel_open = !m.panel_open;
        m.kept = true;
        crate::store::set(&key, Some(if m.panel_open { "1" } else { "0" }));
        self.mission_read(cx);
    }

    // ---- The view ----

    fn mission_clamp(&mut self) {
        let m = &mut self.mission;
        let (cw, ch) = m.board.size;
        m.v = layout::clamp_view(m.v, m.board.w, m.board.h, cw, ch);
    }

    /// The whole board, with every Host: from the top, smaller when it is
    /// wider or taller than the view.
    pub(super) fn mission_fit(&mut self) {
        let m = &mut self.mission;
        let (cw, ch) = m.board.size;
        let (w, h) = (m.board.w.max(1.), m.board.h.max(1.));
        let z = (cw / w).min(ch / h).min(1.);
        m.v = View { x: 0., y: 0., z: z.max(layout::ZOOM_MIN) };
        self.mission_clamp();
    }

    /// The zoom changed by `f`, with the board's point under `at` held there.
    pub(super) fn mission_zoom(&mut self, f: f32, at: Option<(f32, f32)>) {
        let m = &mut self.mission;
        let (cw, ch) = m.board.size;
        let (px, py) = at.unwrap_or((cw / 2., ch / 2.));
        m.v = layout::zoom_view(m.v, f, px, py);
        self.mission_clamp();
    }

    /// Lights a card by its key. `pan`: bring the card into view, for keys.
    /// The pointer is already on it. The card's Host reads its screen on the
    /// next frame.
    pub(super) fn mission_light(&mut self, key: Option<String>, pan: bool, cx: &mut Context<Self>) {
        let Some(key) = key else { return };
        let m = &mut self.mission;
        let Some(r) = m.board.card(&key) else {
            return;
        };
        if pan {
            let (cw, ch) = m.board.size;
            m.v = layout::reveal(m.v, r, cw, ch, 16.);
        }
        if m.board.lit.as_deref() != Some(key.as_str()) {
            m.board.lit = Some(key);
            cx.notify();
        }
        self.mission_clamp();
    }

    /// The next waiting card after the lit one, around the board.
    fn next_waiting_card(&self) -> Option<String> {
        let board = &self.mission.board;
        let ids = &board.waiting;
        let i = ids.iter().position(|(key, _)| Some(key) == board.lit.as_ref());
        ids.get(i.map_or(0, |i| (i + 1) % ids.len())).map(|(key, _)| key.clone())
    }

    /// To the lit card's session on its Host, maximized or not.
    fn mission_go(&mut self, max: bool) {
        let board = &self.mission.board;
        let Some((route, id)) = board.lit.as_deref().and_then(|l| board.route_of(l)) else {
            return;
        };
        self.mission_to(route, id, max);
    }

    /// An arrow: the nearest card that way on the board, in any Host. At the edge, the light stays.
    fn mission_move(&mut self, dir: Dir, cx: &mut Context<Self>) {
        let m = &self.mission;
        let cards = &m.board.cards;
        let Some((lit, r)) = m.board.lit.clone().and_then(|l| Some((l.clone(), m.board.card(&l)?))) else {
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
        let Some(n) = m.board.card(&id) else {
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
    fn pick_mission_skipper(&mut self, n: usize, cx: &mut Context<Self>) {
        let board = &self.mission.board;
        let Some(key) = n.checked_sub(1).and_then(|i| board.numbered.get(i)).cloned() else {
            return;
        };
        if self.mission.which == Which::Crew {
            if board.card(&key).is_none() {
                return;
            }
            self.mission_light(Some(key.clone()), false, cx);
        }
        if let Some((route, id)) = self.mission.board.route_of(&key) {
            self.mission_to(route, id, false);
        }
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
        let at = match m.board.lit.as_deref().and_then(|l| m.board.card(l)) {
            Some(r) => gpui::point(
                o.x + gpui::px(r.x * m.v.z + m.v.x),
                o.y + gpui::px((r.y + r.h) * m.v.z + m.v.y),
            ),
            None => o,
        };
        self.ctx = Some(crate::ui::CtxMenu {
            title: i18n::tr("section.missionControl").into(),
            entries: vec![crate::ui::Entry::Item(crate::ui::Item {
                icon: None,
                glyph: false,
                flip: false,
                label: i18n::tr("mission.fit").into(),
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
        if self.mission.which == Which::Schedules && self.schedule_command(cmd, cx) {
            return true;
        }
        // The Recorder takes the moves, the acts and the time keys while it shows.
        if self.mission.which == Which::Recorder && self.recorder_run(cmd, cx) {
            return true;
        }
        match cmd {
            C::Move(dir) => self.mission_move(dir, cx),
            C::Go | C::GoAlt => self.mission_go(false),
            C::GoMax => self.mission_go(true),
            C::View => {
                let next = match self.mission.which {
                    Which::Crew => Which::Recorder,
                    Which::Recorder => Which::Schedules,
                    Which::Schedules => Which::Crew,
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
        if self.mission.which == Which::Schedules
            && let Some(taken) = self.schedule_key(key, m, window, cx)
        {
            return taken;
        }
        let in_search = self.input_focus.as_deref() == Some(FIELD);
        let has_text = !self.input_text(FIELD).is_empty();
        // The number keys: the Skipper card with that number.
        if let Some(n) = crate::input::project_digit(key, m) {
            if self.mission.which != Which::Schedules {
                self.pick_mission_skipper(n, cx);
            }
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
            return shortcut;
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
            return self.mission_run(BoardCommand::Fit, window, cx);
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

    /// The card under a point of the canvas, by its key. A face is its card.
    fn card_at(&self, x: f32, y: f32) -> Option<String> {
        let m = &self.mission;
        let (wx, wy) = ((x - m.v.x) / m.v.z, (y - m.v.y) / m.v.z);
        let hit = |r: &Rect| wx >= r.x && wx < r.x + r.w && wy >= r.y && wy < r.y + r.h;
        let b = &m.board;
        // An agent's terminal stands over a Skipper's lines.
        b.cards
            .iter()
            .rev()
            .find(|(key, r)| !b.faces.contains(key) && hit(r))
            .or_else(|| b.cards.iter().find(|(key, r)| b.faces.contains(key) && hit(r)))
            .map(|(key, _)| key.clone())
    }

    /// The column whose own name is under a point of the canvas.
    fn head_at(&self, x: f32, y: f32) -> Option<Rect> {
        let m = &self.mission;
        let (wx, wy) = ((x - m.v.x) / m.v.z, (y - m.v.y) / m.v.z);
        m.board
            .heads
            .iter()
            .find(|(r, _)| wx >= r.x && wx < r.x + r.w && wy >= r.y && wy < r.y + r.h)
            .map(|(_, column)| *column)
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
                && Some(&id) != self.mission.board.lit.as_ref()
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
        if let Some(column) = pan.head {
            let first =
                layout::nav_nearest(&self.mission.board.cards, (column.x, column.y), Some(column));
            return self.mission_light(first, false, cx);
        }
        if let Some(id) = pan.id {
            self.mission_light(Some(id), false, cx);
            self.mission_go(false);
        }
    }

    /// The wheel pans. With Ctrl, it zooms at the pointer. Shift+wheel pans sideways.
    pub fn mission_wheel(&mut self, at: Point<Pixels>, dx: f32, dy: f32, m: Modifiers) {
        if crate::keys::primary_gesture(m) {
            let p = self.canvas_point(at);
            self.mission_zoom((dy * 0.0015).exp(), Some(p));
        } else {
            let v = &mut self.mission.v;
            v.x += if m.shift && dy != 0. { dy } else { dx };
            v.y += if m.shift { 0. } else { dy };
            self.mission_clamp();
        }
    }
}
