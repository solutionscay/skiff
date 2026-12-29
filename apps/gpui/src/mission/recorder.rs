//! The Recorder: Mission control's second view, as
//! `workspace/missionControl/recorder.ts` and `recorderModel.ts` of the
//! desktop app have it. One lane for each session on a time axis, with the
//! session's states over time: Admiral, each Skipper scope (a restarted
//! Skipper keeps its lane) and each worker agent session, in the tree's
//! order. The states come from skiffd's session state log, read here
//! read-only, and from the live sessions, so past waits show at their true
//! length. With no log, the lanes show the live sessions from the time the
//! view opened.
//!
//! Each connected Host has one block of lanes, one under the other, with a
//! head when more than one Host shows or the one Host is not up. Each Host
//! keeps its lanes, tasks and log in its own `Recorder`. The shown Host's
//! `Recorder` holds the window and the lit lane for all of them.
//!
//! The name column stays in place; the timeline shows the window. A window
//! that ends at now follows at a fixed scale. The window's length is kept
//! for the next open.
mod navigator;
mod tasks;
use navigator::{Drag, Strip, duration};
use skiff_client::ledger::{self, Row};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
};
use tasks::{Mark, Tone};

use gpui::{
    AnyElement, Bounds, Context, FontWeight, MouseButton, Pixels, ScrollEvent, ScrollHandle,
    SharedString, Window, canvas, div, prelude::*, px, rgb, svg,
};
use skiff_core::session::{SessionInfo, SessionState};

use super::{
    Block, card_key, crew::text_w, key_parts, layout::BoardCommand, layout::Dir, now_ms,
};
use crate::{Workspace, face::motion::Life, icons, theme::mix};

const SEC: f64 = 1000.;
const MIN: f64 = 60. * SEC;
const HOUR: f64 = 60. * MIN;
const DAY: f64 = 24. * HOUR;
/// The shortest window, and the reach with no retention read: 30 days.
const MIN_LEN: f64 = MIN;
const LOG_DAYS: f64 = 30.;
/// Where the window's length is kept between opens.
const LEN_KEY: &str = "skiff.recorder.len";
/// The name column, the axis head, a head's lane and a worker's.
const NAME_W: f32 = 400.;
const HEAD_H: f32 = 28.;
const LANE_HEAD: f32 = 48.;
const LANE_H: f32 = 22.;
/// From a lane's foot to its state line, and a turn's height on it.
const FOOT: f32 = 8.;
const TURN: f32 = 3.;
/// The most transitions one read keeps: the newest stay.
const READ_MAX: usize = 40_000;

/// The window. `len`: its length, less the pad. `at`: the time at its end,
/// less the pad. `follow`: it ends at now, so the scale stays fixed while time passes.
#[derive(Clone, Copy)]
struct Win {
    len: f64,
    at: f64,
    follow: bool,
}

/// The room after the window's end: 6% of the length, at least 30 s.
fn pad(len: f64) -> f64 {
    (0.06 * len).max(30. * SEC)
}

fn clamp_len(len: f64, now: f64, reach: f64) -> f64 {
    len.min((now - reach).max(MIN_LEN)).max(MIN_LEN)
}

impl Win {
    /// What the window covers now: start and end in ms.
    fn range(&self, now: f64) -> (f64, f64) {
        let at = if self.follow { now } else { self.at };
        (at - self.len, at + pad(self.len))
    }

    /// "The last N", following.
    fn last(len: f64, now: f64, reach: f64) -> Win {
        Win {
            len: clamp_len(len, now, reach),
            at: now,
            follow: true,
        }
    }

    /// A window after a move: an end at now, past it, or within 10% of the
    /// length from now follows. `back`: the person moved it back, so it
    /// stops following. No start before the reach.
    fn settle(self, now: f64, reach: f64, back: bool) -> Win {
        let len = clamp_len(self.len, now, reach);
        let at = self.at.max(reach + len).min(now);
        if at >= now || (!back && at >= now - 0.1 * len) {
            Win {
                len,
                at: now,
                follow: true,
            }
        } else {
            Win {
                len,
                at,
                follow: false,
            }
        }
    }

    fn pan(self, ms: f64, now: f64, reach: f64) -> Win {
        let at = if self.follow { now } else { self.at };
        Win {
            at: at + ms,
            ..self
        }
        .settle(now, reach, ms < 0.)
    }

    /// The window `f` times as long. A following window keeps following; another keeps its middle.
    fn zoom(self, f: f64, now: f64, reach: f64) -> Win {
        let len = clamp_len(self.len * f, now, reach);
        if self.follow {
            return Win {
                len,
                at: now,
                follow: true,
            };
        }
        Win {
            len,
            at: self.at + (len - self.len) / 2.,
            follow: false,
        }
        .settle(now, reach, false)
    }
}

/// The shortest round step that gives eight labels or fewer over `span` ms.
fn tick_step(span: f64) -> f64 {
    let steps = [5., 10., 15., 30.]
        .map(|s| s * SEC)
        .into_iter()
        .chain([1., 2., 5., 10., 15., 30.].map(|m| m * MIN))
        .chain([1., 2., 3., 4., 6.].map(|h| h * HOUR));
    for s in steps {
        if span / s <= 8. {
            return s;
        }
    }
    if span / 6. / HOUR <= 8. {
        6. * HOUR
    } else {
        (span / DAY / 8.).ceil() * DAY
    }
}

/// A bar's least width in px: 4 at 1 h or less, 8 at 4 h or more.
fn min_bar(span: f64) -> f32 {
    if span <= HOUR {
        4.
    } else if span >= 4. * HOUR {
        8.
    } else {
        4. + ((4. * (span - HOUR)) / (3. * HOUR)).round() as f32
    }
}

/// The zone's offset east of UTC at `ms`, in ms, and its local date and time.
fn local(ms: f64) -> (f64, libc::tm) {
    let secs = (ms / 1000.) as libc::time_t;
    // SAFETY: `localtime_r` writes only the `tm` it is given.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&secs, &mut tm);
        tm
    };
    (tm.tm_gmtoff as f64 * 1000., tm)
}

/// A tick's words: the time, with seconds on a step under a minute, and the date on a day's first tick.
fn axis_label(at: f64, step: f64, first: bool) -> String {
    let (_, tm) = local(at);
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let date = format!("{} {}", MONTHS[(tm.tm_mon as usize).min(11)], tm.tm_mday);
    if step >= DAY || (tm.tm_hour == 0 && tm.tm_min == 0 && tm.tm_sec == 0) {
        return date;
    }
    let mut time = super::clock_time(at as u64);
    if crate::timeset::hour12() {
        if step >= MIN && tm.tm_min == 0 {
            time = time.replace(":00", "")
        } else {
            time.truncate(time.find(' ').unwrap_or(time.len()));
        }
    }
    if step < MIN {
        time.push_str(&format!(":{:02}", tm.tm_sec))
    }
    if first {
        format!("{date} {time}")
    } else {
        time
    }
}

/// A state a bar draws.
#[derive(Clone, Copy, PartialEq, Debug)]
enum St {
    Shell,
    Idle,
    Working,
    Waiting,
}

/// A state from `at` on.
#[derive(Clone, PartialEq, Debug)]
struct Pt {
    at: f64,
    /// `None`: the exit.
    state: Option<St>,
    cause: Option<String>,
    msg: Option<String>,
}

fn same(a: &Pt, b: &Pt) -> bool {
    a.state == b.state && a.cause == b.cause
}

/// One session on a lane: from its start to its exit, or to now while it runs.
#[derive(Clone, Debug)]
struct Run {
    key: String,
    /// The ledger addresses this generation even before the log arrives.
    generation: f64,
    id: String,
    start: f64,
    end: Option<f64>,
    /// It ended with the daemon: a dotted end.
    lost: bool,
    points: Vec<Pt>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum LaneKind {
    Admiral,
    Fleet,
    Project,
    Other,
    Worker,
}

#[derive(Clone, Debug)]
pub struct Lane {
    key: String,
    kind: LaneKind,
    /// Its group: the key of the head lane over it.
    group: String,
    order: usize,
    /// A head's Skipper scope.
    scope: Option<String>,
    name: String,
    /// The program a worker ran.
    agent: Option<String>,
    /// A worker's mark: the live session's agent, else the program's.
    icon: &'static str,
    runs: Vec<Run>,
    /// The session that runs on the lane now.
    live: Option<String>,
    /// The scope has a Skipper in the data, so the head shows a face.
    face: bool,
    tasked: bool,
}

/// One session of the log.
struct LogSession {
    id: String,
    started: f64,
    ended: Option<f64>,
    actor: Option<String>,
    agent: Option<String>,
    name: Option<String>,
    cwd: String,
}

struct LogRow {
    session: String,
    at: f64,
    state: String,
    cause: Option<String>,
    msg: Option<String>,
}

/// One read of the session log, for `[from, to]`.
pub struct Log {
    from: f64,
    to: f64,
    sessions: Vec<LogSession>,
    rows: Vec<LogRow>,
    /// The log's retention in days. 0: all rows stay.
    days: f64,
    tasks: Vec<Row>,
    results: HashSet<String>,
}

/// Reads skiffd's session log for `[from, to]`: the sessions that overlap
/// it, each transition in it, and each session's last one before it.
/// `Ok(None)`: this skiffd keeps no log.
fn read_log(file: PathBuf, from: f64, to: f64) -> Result<Option<Log>, String> {
    if !file.is_file() {
        return Ok(None);
    }
    let fail = |e: rusqlite::Error| e.to_string();
    let flags =
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let db = rusqlite::Connection::open_with_flags(&file, flags).map_err(fail)?;
    db.busy_timeout(std::time::Duration::from_secs(2))
        .map_err(fail)?;
    let (a, b) = (from as i64, to as i64);
    let mut q = db
        .prepare(
            "SELECT id, started_at, ended_at, actor, agent, name, cwd FROM sessions \
             WHERE started_at <= ?2 AND (ended_at IS NULL OR ended_at >= ?1) ORDER BY started_at",
        )
        .map_err(fail)?;
    let sessions: Vec<LogSession> = q
        .query_map([a, b], |r| {
            Ok(LogSession {
                id: r.get(0)?,
                started: r.get::<_, i64>(1)? as f64,
                ended: r.get::<_, Option<i64>>(2)?.map(|v| v as f64),
                actor: r.get(3)?,
                agent: r.get(4)?,
                name: r.get(5)?,
                cwd: r.get(6)?,
            })
        })
        .map_err(fail)?
        .filter_map(Result::ok)
        .collect();
    let row = |r: &rusqlite::Row| {
        Ok(LogRow {
            session: r.get(0)?,
            at: r.get::<_, i64>(1)? as f64,
            state: r.get(2)?,
            cause: r.get(3)?,
            msg: r.get(4)?,
        })
    };
    // The newest rows of the window, then oldest first.
    let mut q = db
        .prepare(&format!(
            "SELECT session, at, state, coalesce(kind,cause), msg FROM transitions \
             WHERE at >= ?1 AND at <= ?2 ORDER BY at DESC LIMIT {READ_MAX}"
        ))
        .map_err(fail)?;
    let mut rows: Vec<LogRow> = q
        .query_map([a, b], row)
        .map_err(fail)?
        .filter_map(Result::ok)
        .collect();
    rows.reverse();
    // Each session's state at the window's start: its last row before it.
    let mut q = db
        .prepare(
            "SELECT session, at, state, coalesce(kind,cause), msg FROM transitions \
             WHERE session = ?1 AND at < ?2 ORDER BY at DESC LIMIT 1",
        )
        .map_err(fail)?;
    let mut before = Vec::new();
    let mut asked: HashSet<&str> = HashSet::new();
    for s in &sessions {
        if !asked.insert(&s.id) {
            continue;
        }
        if let Ok(r) = q.query_row((s.id.as_str(), a), row) {
            before.push(r);
        }
    }
    before.sort_by(|x, y| x.at.total_cmp(&y.at));
    before.extend(rows);
    let days = skiff_core::config::load().map_or(LOG_DAYS, |c| f64::from(c.sessions.log_days()));
    let ledger_path = ledger::path().map_err(|e| e.to_string())?;
    let mut tasks =
        ledger::span(&ledger_path, from as u64, to as u64, 4000).map_err(|e| e.to_string())?;
    ledger::mark_live(&skiff_core::state::socket(), None, &mut tasks);
    let home = dirs::home_dir();
    let results = tasks
        .iter()
        .filter(|r| {
            r.result_path.as_ref().is_some_and(|path| {
                ledger::result_file(&ledger_path, path, home.as_deref()).is_ok()
            })
        })
        .map(|r| r.uid.clone())
        .collect();
    Ok(Some(Log {
        from,
        to,
        sessions,
        rows: before,
        days,
        tasks,
        results,
    }))
}

pub struct Recorder {
    win: Win,
    strip: Strip,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    drag: Option<Drag>,
    suppress_click: bool,
    show_quiet: bool,
    quiet: usize,
    sweep: f64,
    built: f64,
    last_size: (Pixels, Pixels),
    marks: Vec<Mark>,
    stops: Vec<(String, String)>,
    sums: HashMap<String, Vec<(char, String)>>,
    columns: Vec<(f64, [usize; 3])>,
    slice: f64,
    /// This Host's lit lane or task on a lane. The board sets it from its own.
    lit: Option<String>,
    /// The board over all Hosts: the lit lane or task by Host and key, each
    /// stop with its line, the activity and the quiet lanes of all Hosts,
    /// the lanes that wait, and for each block its head and its hidden lanes.
    board_lit: Option<String>,
    board_stops: Vec<(String, usize)>,
    board_columns: Vec<(f64, [usize; 3])>,
    board_quiet: usize,
    board_waits: Vec<String>,
    heads: Vec<(bool, usize)>,
    /// The session the board opened on, for the first light.
    focus: Option<String>,
    first_draw: bool,
    /// When the view opened: with no log, a lane starts there.
    opened: f64,
    /// The states the open view saw, by run key.
    seen: HashMap<String, Vec<Pt>>,
    log: Option<Log>,
    /// This skiffd keeps no log.
    none: bool,
    error: Option<String>,
    reading: bool,
    read_at: f64,
    /// The lanes on screen, as the last frame built them.
    lanes: Vec<Lane>,
    scroll: ScrollHandle,
    /// Where the timeline stood at the last paint.
    time: Rc<Cell<Bounds<Pixels>>>,
}

impl Recorder {
    pub fn new() -> Self {
        Self {
            strip: Strip::default(),
            bounds: Default::default(),
            drag: None,
            suppress_click: false,
            show_quiet: false,
            quiet: 0,
            sweep: 0.,
            built: 0.,
            last_size: Default::default(),
            marks: Vec::new(),
            stops: Vec::new(),
            sums: HashMap::new(),
            columns: Vec::new(),
            board_lit: None,
            board_stops: Vec::new(),
            board_columns: Vec::new(),
            board_quiet: 0,
            board_waits: Vec::new(),
            heads: Vec::new(),
            slice: MIN,
            win: Win {
                len: HOUR,
                at: 0.,
                follow: true,
            },
            lit: None,
            focus: None,
            first_draw: true,
            opened: 0.,
            seen: HashMap::new(),
            log: None,
            none: false,
            error: None,
            reading: false,
            read_at: 0.,
            lanes: Vec::new(),
            scroll: ScrollHandle::new(),
            time: Default::default(),
        }
    }

    /// The view shows, following. `focus`: the session to light, by its card key.
    pub fn opened(&mut self, focus: Option<String>) {
        let now = now_ms() as f64;
        let kept = crate::store::get(LEN_KEY)
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(HOUR);
        self.win = Win::last(kept, now, now - LOG_DAYS * DAY);
        self.reset_nav();
        self.lanes.clear();
        self.none = false;
        self.error = None;
        self.opened = now;
        self.focus = focus;
        self.first_draw = true;
        self.stops.clear();
        self.suppress_click = false;
        self.lit = None;
        self.board_lit = None;
        self.board_stops.clear();
        self.board_waits.clear();
        self.heads.clear();
        self.seen.clear();
        self.log = None;
        self.read_at = 0.;
    }

    /// What every Host's lanes follow: the window, the strip and the sizes.
    fn shared(&self) -> Shared {
        Shared {
            win: self.win,
            strip: self.strip,
            drag: self.drag,
            show_quiet: self.show_quiet,
            opened: self.opened,
            bounds: self.bounds.clone(),
            time: self.time.clone(),
        }
    }

    /// In a parked Host's `Recorder`: takes the board's window. A view that
    /// opened again starts this Host's lanes again, and a new window or a
    /// change of the quiet lanes works its set of lanes out again.
    fn adopt(&mut self, s: &Shared) {
        if self.opened != s.opened {
            self.opened = s.opened;
            self.lanes.clear();
            self.stops.clear();
            self.marks.clear();
            self.seen.clear();
            self.log = None;
            self.none = false;
            self.error = None;
            self.read_at = 0.;
            self.lit = None;
            self.sweep = 0.;
        }
        let w = self.win;
        if w.len != s.win.len
            || w.at != s.win.at
            || w.follow != s.win.follow
            || self.show_quiet != s.show_quiet
        {
            self.sweep = 0.;
        }
        self.win = s.win;
        self.strip = s.strip;
        self.drag = s.drag;
        self.show_quiet = s.show_quiet;
        self.bounds = s.bounds.clone();
        self.time = s.time.clone();
    }

    /// The reach: the start of the session log's retention.
    fn reach(&self, now: f64) -> f64 {
        match self.log.as_ref().map(|l| l.days) {
            Some(d) if d > 0. => now - d * DAY,
            Some(_) => {
                let oldest = self
                    .log
                    .as_ref()
                    .and_then(|l| l.sessions.first())
                    .map_or(now, |s| s.started);
                oldest.min(now - LOG_DAYS * DAY)
            }
            None => now - LOG_DAYS * DAY,
        }
    }

    fn set_win(&mut self, w: Win) {
        self.sweep = 0.;
        self.win = w;
        crate::store::set(LEN_KEY, Some(&format!("{}", w.len.round())));
    }
}

/// The board's window, for a parked Host's `Recorder`.
struct Shared {
    win: Win,
    strip: Strip,
    drag: Option<Drag>,
    show_quiet: bool,
    opened: f64,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    time: Rc<Cell<Bounds<Pixels>>>,
}

/// What a Host's lanes give the board.
struct HostLanes {
    lanes: usize,
    /// The quiet lanes that hide, and all its quiet lanes.
    hidden: usize,
    quiet: usize,
    /// Each stop with the place of its lane among this Host's lanes.
    stops: Vec<(String, usize)>,
    lit: Option<String>,
    /// The lane of the session the board opened on.
    focus: Option<String>,
    /// The lanes that wait now, each with the time its wait began.
    waits: Vec<(f64, String)>,
    columns: Vec<(f64, [usize; 3])>,
}

impl HostLanes {
    fn quiet_all(&self) -> usize {
        self.quiet
    }
}

/// A remote Host's reply as a read of the log. Its ledger work is not read here.
fn host_log(log: skiff_host_api::HostSessionLog, from: f64, to: f64) -> Log {
    Log {
        from,
        to,
        sessions: log
            .sessions
            .into_iter()
            .map(|s| LogSession {
                id: s.id,
                started: s.started_at as f64,
                ended: s.ended_at.map(|v| v as f64),
                actor: s.actor,
                agent: s.agent,
                name: s.name,
                cwd: s.cwd,
            })
            .collect(),
        rows: log
            .transitions
            .into_iter()
            .map(|t| LogRow {
                session: t.session,
                at: t.at as f64,
                state: t.state,
                cause: t.kind.or(t.cause),
                msg: t.msg,
            })
            .collect(),
        days: log.log_days.map_or(LOG_DAYS, f64::from),
        tasks: Vec::new(),
        results: HashSet::new(),
    }
}

fn run_key(id: &str, started: f64) -> String {
    format!("{id}@{started}")
}

/// The agent this session ran exited and the shell runs in front.
fn shell_now(s: &SessionInfo) -> bool {
    if s.state == SessionState::Done || s.resume.is_some() {
        return false;
    }
    s.agent_exit.is_some()
        || s.was
            .as_ref()
            .is_some_and(|w| s.foreground_program.as_deref() != Some(w.agent.as_str()))
}

/// A live session's state as a point at `at`.
fn live_point(s: &SessionInfo, at: f64) -> Pt {
    let state = match s.state {
        SessionState::Done => None,
        _ if shell_now(s) => Some(St::Shell),
        SessionState::Waiting => Some(St::Waiting),
        SessionState::Working => Some(St::Working),
        SessionState::Idle => Some(St::Idle),
    };
    let report = s.waiting_cause.as_deref() == Some("report");
    Pt {
        at,
        state,
        cause: match state {
            Some(St::Waiting) => s.waiting_cause.clone(),
            Some(St::Working) if s.program_status.as_ref().is_some_and(|p| p.stalled) => {
                Some("stalled".into())
            }
            _ => None,
        },
        msg: if state == Some(St::Waiting) && report {
            s.program_status.as_ref().and_then(|p| p.msg.clone())
        } else {
            None
        },
    }
}

/// A state span on a bar, in px from the window's start.
struct Seg {
    x0: f32,
    x1: f32,
    state: St,
    wait: Option<String>,
    stalled: bool,
    /// It runs to now.
    now: bool,
}

/// A session's bar at the window's scale. `tw`: the timeline's width in px.
/// The bar starts at the session's start and ends at its exit, else at now.
/// A span narrower than 1 px merges into its neighbor; a wait keeps 2 px.
fn bar_of(
    r: &Run,
    start: f64,
    end: f64,
    now: f64,
    tw: f32,
    least: f32,
) -> Option<(f32, f32, Vec<Seg>)> {
    let stop = r.end.unwrap_or(now);
    let k = f64::from(tw) / (end - start).max(1.);
    let x = |ms: f64| ((ms - start) * k) as f32;
    let (bx0, bx1) = (x(r.start), x(stop).max(x(r.start) + least));
    if bx1 < 0. || bx0 > tw {
        return None;
    }
    let clip = |v: f32| v.clamp(0., tw);
    let mut raw: Vec<Seg> = Vec::new();
    let mut push = |p: Option<&Pt>, a: f64, b: f64| {
        if b < start || a > end {
            return;
        }
        raw.push(Seg {
            x0: clip(x(a)),
            x1: clip(x(b)),
            state: p.and_then(|p| p.state).unwrap_or(St::Idle),
            wait: p.filter(|p| p.state == Some(St::Waiting)).map(|p| {
                let cause = p.cause.as_deref().unwrap_or("waiting");
                let word = match (cause, p.msg.as_deref()) {
                    ("report", msg) => msg.unwrap_or("waiting").to_owned(),
                    (_, Some(msg)) => format!("{cause}: {msg}"),
                    _ => cause.to_owned(),
                };
                format!("{}  {word}", duration(b - a))
            }),
            stalled: p.is_some_and(|p| p.cause.as_deref() == Some("stalled")),
            now: r.end.is_none() && b >= stop,
        });
    };
    let pts = &r.points;
    // Before the first state the log holds: idle.
    if pts.first().is_none_or(|p| p.at > r.start) {
        push(None, r.start, pts.first().map_or(stop, |p| p.at.min(stop)));
    }
    for (i, p) in pts.iter().enumerate() {
        let a = p.at.max(r.start);
        if a > end || a > stop {
            break;
        }
        push(Some(p), a, pts.get(i + 1).map_or(stop, |n| n.at.min(stop)));
    }
    let mut segs: Vec<Seg> = Vec::new();
    for s in raw {
        match segs.last_mut() {
            Some(prev) if s.state != St::Waiting && s.x1 - s.x0 < 1. => prev.x1 = prev.x1.max(s.x1),
            Some(prev)
                if prev.state == s.state && prev.stalled == s.stalled && s.state != St::Waiting =>
            {
                prev.x1 = s.x1;
                prev.now = s.now;
            }
            _ => segs.push(s),
        }
    }
    if let Some(last) = segs.last_mut() {
        last.x1 = last.x1.max(clip(bx1));
    }
    for s in &mut segs {
        if s.state == St::Waiting {
            s.x1 = s.x1.max(s.x0 + 2.);
        }
    }
    Some((clip(bx0), clip(bx1), segs))
}

impl Workspace {
    /// The heads in the tree's order: Admiral, the projects in no fleet, then each fleet with its projects.
    fn recorder_groups(&self) -> Vec<(String, LaneKind, String)> {
        let mut out = vec![(
            "grand".to_owned(),
            LaneKind::Admiral,
            self.main_name.clone(),
        )];
        for (fleet, projects) in self.tree_sections() {
            if let Some(f) = fleet {
                out.push((format!("fleet:{f}"), LaneKind::Fleet, f));
            }
            for p in projects {
                let name = &self.projects[p].name;
                out.push((name.clone(), LaneKind::Project, name.clone()));
            }
        }
        out
    }

    /// Every lane the data can show, in the tree's order: a head for each
    /// group, a lane for each Skipper scope with its sessions one after the
    /// other, and one for each worker agent session. A plain shell gets none.
    fn build_lanes(&self, rows: &[Row]) -> Vec<Lane> {
        struct Info {
            run: Run,
            actor: Option<String>,
            agent: Option<String>,
            name: Option<String>,
            cwd: String,
            live: Option<usize>,
        }
        let rec = &self.mission.rec;
        let mut infos: Vec<Info> = Vec::new();
        let mut by_key: HashMap<String, usize> = HashMap::new();
        for s in rec.log.iter().flat_map(|l| &l.sessions) {
            let key = run_key(&s.id, s.started);
            by_key.insert(key.clone(), infos.len());
            infos.push(Info {
                run: Run {
                    key,
                    id: s.id.clone(),
                    generation: s.started,
                    start: s.started,
                    end: s.ended,
                    lost: false,
                    points: Vec::new(),
                },
                actor: s.actor.clone(),
                agent: s.agent.clone(),
                name: s.name.clone(),
                cwd: s.cwd.clone(),
                live: None,
            });
        }
        // A transition belongs to the session with its id and the newest start at or before it.
        let mut starts: HashMap<&str, Vec<(f64, usize)>> = HashMap::new();
        for (i, s) in rec.log.iter().flat_map(|l| &l.sessions).enumerate() {
            starts.entry(&s.id).or_default().push((s.started, i));
        }
        for tr in rec.log.iter().flat_map(|l| &l.rows) {
            let Some(list) = starts.get(tr.session.as_str()) else {
                continue;
            };
            let Some(&(_, i)) = list.iter().rev().find(|(start, _)| *start <= tr.at) else {
                continue;
            };
            let run = &mut infos[i].run;
            let state = match tr.state.as_str() {
                "exit" => {
                    run.end.get_or_insert(tr.at);
                    run.lost = tr.cause.as_deref() == Some("lost");
                    continue;
                }
                "working" => St::Working,
                "waiting" => St::Waiting,
                "idle" => St::Idle,
                "shell" => St::Shell,
                _ => continue,
            };
            run.points.push(Pt {
                at: tr.at,
                state: Some(state),
                cause: tr.cause.clone(),
                msg: tr.msg.clone(),
            });
        }
        let has_log = rec.log.is_some();
        for (si, sc) in self.screens.iter().enumerate() {
            let s = &sc.info;
            let key = run_key(&s.id, s.started_at as f64);
            let i = *by_key.entry(key.clone()).or_insert_with(|| {
                // With no log, the view knows a session's states from the time it opened.
                let start = if has_log {
                    s.started_at as f64
                } else {
                    (s.started_at as f64).max(rec.opened)
                };
                infos.push(Info {
                    run: Run {
                        key,
                        id: s.id.clone(),
                        generation: s.started_at as f64,
                        start,
                        end: None,
                        lost: false,
                        points: Vec::new(),
                    },
                    actor: None,
                    agent: None,
                    name: None,
                    cwd: s.cwd.display().to_string(),
                    live: None,
                });
                infos.len() - 1
            });
            let info = &mut infos[i];
            info.live = Some(si);
            if s.coordinator {
                info.actor = Some("admiral".into());
            } else if let Some(sk) = &s.skipper
                && info.actor.is_none()
            {
                info.actor = Some(format!("skipper:{sk}"));
            }
        }
        // The states the open view saw stand where the log does not hold
        // them yet: skiffd holds and batches its writes.
        for info in &mut infos {
            let Some(obs) = rec.seen.get(&info.run.key) else {
                continue;
            };
            let last_log = info
                .run
                .points
                .last()
                .map(|p| p.at)
                .unwrap_or(f64::NEG_INFINITY);
            for p in obs {
                if p.state.is_none() {
                    info.run.end.get_or_insert(p.at);
                    break;
                }
                if p.at > last_log + 5. * SEC || !has_log {
                    if info.run.points.last().is_none_or(|l| !same(l, p)) {
                        info.run.points.push(p.clone());
                    }
                }
            }
            // The latest state the view saw is the session's now.
            if let Some(p) = obs.last().filter(|p| p.state.is_some())
                && info.run.points.last().is_none_or(|l| !same(l, p))
            {
                info.run.points.push(Pt {
                    at: p.at.max(last_log),
                    ..p.clone()
                });
            }
            info.run.points.sort_by(|a, b| a.at.total_cmp(&b.at));
        }

        let groups = self.recorder_groups();
        let mut lanes: Vec<Lane> = Vec::new();
        let head = |lanes: &mut Vec<Lane>,
                    scope: &str,
                    kind: LaneKind,
                    name: &str,
                    order: usize|
         -> usize {
            let key = format!("scope:{scope}");
            match lanes.iter().position(|l| l.key == key) {
                Some(i) => i,
                None => {
                    lanes.push(Lane {
                        group: key.clone(),
                        key,
                        kind,
                        order,
                        scope: Some(scope.to_owned()),
                        name: name.to_owned(),
                        agent: None,
                        icon: "shell",
                        runs: Vec::new(),
                        live: None,
                        tasked: false,
                        face: kind != LaneKind::Project,
                    });
                    lanes.len() - 1
                }
            }
        };
        for (i, (scope, kind, name)) in groups.iter().enumerate() {
            head(&mut lanes, scope, *kind, name, i);
        }
        let mut extra = groups.len();
        infos.sort_by(|a, b| a.run.start.total_cmp(&b.run.start));
        let tasked: HashSet<_> = rows.iter().filter_map(|r| r.pane_id.as_ref()).collect();
        for info in infos {
            let live = info.live.map(|i| &self.screens[i].info);
            let scoped = match info.actor.as_deref() {
                Some("admiral") => Some("grand".to_owned()),
                Some(a) => a.strip_prefix("skipper:").map(str::to_owned),
                None => None,
            };
            if let Some(scope) = scoped {
                let (kind, name) = if scope == "grand" {
                    (LaneKind::Admiral, self.main_name.clone())
                } else if let Some(f) = scope.strip_prefix("fleet:") {
                    (LaneKind::Fleet, f.to_owned())
                } else {
                    (LaneKind::Project, scope.clone())
                };
                let known = lanes.iter().any(|l| l.key == format!("scope:{scope}"));
                let i = head(&mut lanes, &scope, kind, &name, extra);
                if !known {
                    extra += 1;
                }
                let l = &mut lanes[i];
                l.face = true;
                if let Some(s) = live.filter(|s| s.state != SessionState::Done) {
                    l.live = Some(s.id.clone());
                }
                l.runs.push(info.run);
                continue;
            }
            let task = rows
                .iter()
                .filter(|r| {
                    r.kind == "task"
                        && !r.elsewhere
                        && r.pane_id.as_ref() == Some(&info.run.id)
                        && r.pane_gen.is_none_or(|g| g as f64 == info.run.generation)
                })
                .max_by_key(|r| &r.sent_at);
            // A plain shell gets no lane: only a program that is an agent, a pane a task joins, or an agent's session.
            let known = |a: &str| {
                icons::agent_id_kind(a, a) != "other"
                    || self
                        .agents
                        .iter()
                        .flatten()
                        .any(|g| g.id == a || g.command.split_whitespace().next() == Some(a))
            };
            let agentic = info.agent.as_deref().is_some_and(known)
                || tasked.contains(&info.run.id)
                || live.is_some_and(|s| {
                    s.was.is_some() || !matches!(icons::agent_kind(s), "shell" | "other")
                });
            if !agentic {
                continue;
            }
            // The newest task owns the lane. Fall back to the project folder.
            let project = self
                .place(std::path::Path::new(&info.cwd))
                .map(|pl| self.projects[pl.project].name.clone());
            let group = task
                .map(|r| r.owner.clone())
                .filter(|p| lanes.iter().any(|l| l.scope.as_ref() == Some(p)))
                .or(project)
                .and_then(|p| lanes.iter().position(|l| l.key == format!("scope:{p}")))
                .unwrap_or_else(|| match lanes.iter().position(|l| l.key == "other") {
                    Some(i) => i,
                    None => {
                        lanes.push(Lane {
                            key: "other".into(),
                            kind: LaneKind::Other,
                            group: "other".into(),
                            order: usize::MAX,
                            scope: None,
                            name: "Other".into(),
                            agent: None,
                            icon: "shell",
                            runs: Vec::new(),
                            live: None,
                            tasked: false,
                            face: false,
                        });
                        lanes.len() - 1
                    }
                });
            let (group, order) = (lanes[group].key.clone(), lanes[group].order);
            let name = live
                .map(|s| self.card_name(s))
                .or(info.name)
                .unwrap_or_default();
            lanes.push(Lane {
                key: format!("w:{}", info.run.key),
                kind: LaneKind::Worker,
                group,
                order,
                scope: None,
                name,
                icon: match (live, info.agent.as_deref()) {
                    (Some(s), _) => icons::agent_kind(s),
                    (None, Some(a)) => icons::agent_id_kind(a, a),
                    (None, None) => "shell",
                },
                agent: live.map(|s| icons::agent_kind(s).to_owned()).or(info.agent),
                live: live
                    .filter(|s| s.state != SessionState::Done)
                    .map(|s| s.id.clone()),
                runs: vec![info.run],
                tasked: task.is_some(),
                face: false,
            });
        }
        // The tree's order: the groups in order, each head first, then its workers, oldest first.
        lanes.sort_by(|a, b| {
            let first = |l: &Lane| l.runs.first().map_or(0., |r| r.start);
            a.order
                .cmp(&b.order)
                .then((a.kind == LaneKind::Worker).cmp(&(b.kind == LaneKind::Worker)))
                .then(b.tasked.cmp(&a.tasked))
                .then(first(a).total_cmp(&first(b)))
                .then_with(|| a.key.cmp(&b.key))
        });
        lanes
    }

    /// Each frame while the Recorder shows: each Host that is up settles its
    /// own lanes for the board's window. Then the board has the lines, the
    /// stops and the counts of all of them.
    pub(super) fn recorder_settle(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let now = now_ms() as f64;
        let blocks = self.mission_hosts();
        let numbered = self.board_numbers(&blocks);
        let framed = blocks.len() > 1 || blocks.first().is_some_and(|b| !b.up);
        self.mission.rec.sync_strip(now);
        let shared = self.mission.rec.shared();
        let shown = self.hosts.generation;
        let lit = self.mission.rec.board_lit.clone();
        let focus = self.mission.rec.focus.clone();
        let local = |key: &Option<String>, b: &Block| {
            key.as_deref()
                .and_then(key_parts)
                .filter(|(host, _)| *host == b.host)
                .map(|(_, id)| id.to_owned())
        };
        let mut gots: Vec<Option<HostLanes>> = Vec::new();
        for b in &blocks {
            let Some(route) = b.route.filter(|_| b.up) else {
                gots.push(None);
                continue;
            };
            let (own, wanted) = (local(&lit, b), local(&focus, b));
            gots.push(self.with_host(route, |this| {
                if route != shown {
                    this.mission.rec.adopt(&shared);
                }
                this.mission.rec.lit = own;
                this.recorder_host_settle(wanted, cx)
            }));
        }
        // The lines: a Host's head, then its lanes.
        let rec = &mut self.mission.rec;
        let mut line = 0;
        let mut stops: Vec<(String, usize)> = Vec::new();
        let mut waits: Vec<(f64, String)> = Vec::new();
        let mut columns: Vec<(f64, [usize; 3])> = Vec::new();
        let mut focused: Option<String> = None;
        rec.heads.clear();
        rec.board_quiet = 0;
        for (b, got) in blocks.iter().zip(&gots) {
            let (lanes, hidden) = got.as_ref().map_or((0, 0), |g| (g.lanes, g.hidden));
            // A Host shows its head when one of its lanes shows or hides as quiet, or while it is not up.
            let head = framed && (lanes > 0 || hidden > 0 || !b.up);
            rec.heads.push((head, hidden));
            if head {
                line += 1;
            }
            let Some(g) = got else { continue };
            rec.board_quiet += if rec.show_quiet { g.quiet_all() } else { g.hidden };
            stops.extend(g.stops.iter().map(|(k, i)| (card_key(&b.host, k), line + i)));
            waits.extend(g.waits.iter().map(|(at, k)| (*at, card_key(&b.host, k))));
            if focused.is_none() {
                focused = g.focus.as_ref().map(|k| card_key(&b.host, k));
            }
            // The Host whose lane has the light passes it on, or drops it.
            if lit.as_deref().and_then(key_parts).is_some_and(|(host, _)| host == b.host) {
                rec.board_lit = g.lit.as_ref().map(|k| card_key(&b.host, k));
            }
            if columns.len() != g.columns.len() {
                if columns.is_empty() {
                    columns = g.columns.clone();
                }
            } else {
                for (sum, (_, values)) in columns.iter_mut().zip(&g.columns) {
                    for (n, v) in sum.1.iter_mut().zip(values) {
                        *n += v;
                    }
                }
            }
            line += lanes;
        }
        // The lit lane's Host went: no lane has the light.
        if rec.board_lit.as_ref().is_some_and(|l| !stops.iter().any(|(k, _)| k == l)) {
            rec.board_lit = None;
        }
        // The first lanes: the light goes to the session the board opened on, else to the first lane.
        if rec.first_draw && !stops.is_empty() {
            rec.first_draw = false;
            rec.focus = None;
            if rec.board_lit.is_none() {
                rec.board_lit = focused.or_else(|| stops.first().map(|(k, _)| k.clone()));
                if let Some((_, i)) = stops.iter().find(|(k, _)| Some(k) == rec.board_lit.as_ref()) {
                    rec.scroll.scroll_to_item(*i);
                }
            }
        }
        waits.sort_by(|a, b| a.0.total_cmp(&b.0));
        rec.board_waits = waits.into_iter().map(|(_, k)| k).collect();
        rec.board_stops = stops;
        rec.board_columns = columns;
        let board = &mut self.mission.board;
        board.blocks = blocks;
        board.framed = framed;
        board.numbered = numbered;
        // Mission control's shared one-second tick advances a following window.
    }

    /// The Host's session log arrived, for the view that asked for it.
    fn recorder_got(&mut self, opened: f64, got: Result<Option<Log>, String>) {
        let rec = &mut self.mission.rec;
        rec.reading = false;
        if rec.opened != opened {
            return;
        }
        match got {
            Ok(Some(log)) => {
                rec.log = Some(log);
                rec.built = 0.;
                rec.error = None;
            }
            Ok(None) => rec.none = true,
            Err(e) => rec.error = Some(e),
        }
    }

    /// In a Host's context, each frame while the Recorder shows: what the
    /// view saw, the read of this Host's log, and its lanes. `focus`: the
    /// session the board opened on, when it is this Host's.
    fn recorder_host_settle(&mut self, focus: Option<String>, cx: &mut Context<Self>) -> HostLanes {
        let now = now_ms() as f64;
        // The states the open view sees, for the time the log does not hold yet.
        for sc in &self.screens {
            let s = &sc.info;
            let p = live_point(s, now);
            let list = self
                .mission
                .rec
                .seen
                .entry(run_key(&s.id, s.started_at as f64))
                .or_default();
            match list.last() {
                Some(last) if last.state.is_none() || same(last, &p) => {}
                _ => list.push(p),
            }
        }
        let reach = self.mission.rec.reach(now);
        let rec = &mut self.mission.rec;
        rec.sync_strip(now);
        let (start, end) = (rec.strip.s, rec.strip.e);
        let held = rec
            .log
            .as_ref()
            .is_some_and(|l| l.from <= start + SEC && l.to >= end.min(now));
        let stale = rec.strip.e >= now && now - rec.read_at > 5. * SEC;
        if !rec.reading
            && !rec.none
            && rec.drag.is_none()
            && (rec.error.is_none() || now - rec.read_at >= 30. * SEC)
            && (!held || stale || rec.read_at == 0.)
        {
            rec.reading = true;
            rec.read_at = now;
            let opened = rec.opened;
            let span = ((end - start) / 4.).min(HOUR);
            let (from, to) = ((start - span).max(reach), end + span);
            // A working span shorter than 1 px of the window does not show.
            let (a, b) = rec.win.range(now);
            let least = ((b - a) / f64::from(f32::from(rec.time.get().size.width)).max(1.)).max(0.);
            match (self.remote(), self.connection.data.clone()) {
                (false, _) => {
                    let file = skiff_core::state::session_log_path();
                    self.bg(
                        cx,
                        move || read_log(file, from, to),
                        move |this, got, _| this.recorder_got(opened, got),
                    );
                }
                // A remote Host: its own skiffd reads its log.
                (true, Some(c)) => {
                    let rt = self.rt.clone();
                    self.bg(
                        cx,
                        move || {
                            rt.block_on(skiff_client::host::data::session_log(
                                &c,
                                from.max(0.) as u64,
                                to.max(0.) as u64,
                                least as u64,
                                false,
                            ))
                            .map(|log| Some(host_log(log, from, to)))
                            .map_err(|e| e.to_string())
                        },
                        move |this, got, _| this.recorder_got(opened, got),
                    );
                }
                (true, None) => self.mission.rec.reading = false,
            }
        }
        // A drag changes the scale and position only. Keep the same lanes
        // and task stops until release, even as a log read finishes.
        let rec = &mut self.mission.rec;
        let size = (rec.bounds.get().size.width, rec.time.get().size.width);
        let hold = rec.drag.is_some()
            || (rec.sweep != 0. && now - rec.built < 500. && size == rec.last_size);
        if !hold {
            rec.last_size = size;
            rec.built = now;
            let rows = self.recorder_rows();
            let all = self.build_lanes(&rows);
            let rec = &self.mission.rec;
            let slack = 6. * (rec.win.len + pad(rec.win.len))
                / f64::from(f32::from(rec.time.get().size.width)).max(1.);
            let marks = self.recorder_marks(&all, rows, slack);
            let rec = &mut self.mission.rec;
            rec.marks = marks;
            rec.update_lanes(all, now);
        }
        let rec = &self.mission.rec;
        let place = |lane: &str| rec.lanes.iter().position(|l| l.key == lane).unwrap_or(0);
        let waits = rec
            .lanes
            .iter()
            .filter(|l| {
                l.live
                    .as_deref()
                    .and_then(|id| self.find(id))
                    .is_some_and(|i| self.screens[i].info.state == SessionState::Waiting)
            })
            .map(|l| {
                let since = l.runs.last().and_then(|r| r.points.last()).map_or(0., |p| p.at);
                (since, l.key.clone())
            })
            .collect();
        HostLanes {
            lanes: rec.lanes.len(),
            hidden: if rec.show_quiet { 0 } else { rec.quiet },
            quiet: rec.quiet,
            stops: rec.stops.iter().map(|(k, lane)| (k.clone(), place(lane))).collect(),
            lit: rec.lit.clone(),
            focus: focus.and_then(|id| {
                rec.lanes.iter().find(|l| l.live.as_deref() == Some(id.as_str())).map(|l| l.key.clone())
            }),
            waits,
            columns: rec.columns.clone(),
        }
    }

    /// The search matches the name, program and session ids.
    fn lane_found(&self, l: &Lane) -> bool {
        let q = self.input_text(super::FIELD).trim();
        if q.is_empty() {
            return true;
        }
        let id = l.runs.first().map_or("", |r| r.id.as_str());
        super::matches(
            q,
            &format!(
                "{} {} {} {}",
                l.name,
                l.agent.as_deref().unwrap_or_default(),
                id,
                l.live.as_deref().unwrap_or_default()
            ),
        )
    }

    /// Lights a stop of any Host, by its key, and brings its line into view.
    fn recorder_light(&mut self, key: Option<String>) {
        let rec = &mut self.mission.rec;
        let Some((_, line)) = rec.board_stops.iter().find(|(k, _)| Some(k) == key.as_ref()) else {
            return;
        };
        rec.scroll.scroll_to_item(*line);
        rec.board_lit = key;
    }

    /// The Recorder's own commands. `false`: the board runs it.
    pub(super) fn recorder_run(&mut self, cmd: BoardCommand, cx: &mut Context<Self>) -> bool {
        use BoardCommand as C;
        let now = now_ms() as f64;
        let reach = self.mission.rec.reach(now);
        let w = self.mission.rec.win;
        let len = w.len;
        let step = |this: &mut Self, dir: i32| {
            let rec = &this.mission.rec;
            let n = rec.board_stops.len() as i32;
            if n == 0 {
                return;
            }
            let at = rec
                .board_lit
                .as_ref()
                .and_then(|k| rec.board_stops.iter().position(|(id, _)| id == k));
            let next = at.map_or(if dir > 0 { 0 } else { n - 1 }, |i| {
                (i as i32 + dir).clamp(0, n - 1)
            }) as usize;
            let key = rec.board_stops[next].0.clone();
            this.recorder_light(Some(key));
        };
        match cmd {
            C::Move(Dir::Up) => step(self, -1),
            C::Move(Dir::Down) => step(self, 1),
            C::Move(Dir::Left) => self.mission.rec.set_win(w.pan(-len / 10., now, reach)),
            C::Move(Dir::Right) => self.mission.rec.set_win(w.pan(len / 10., now, reach)),
            C::PageBack => self.mission.rec.set_win(w.pan(-len, now, reach)),
            C::PageFwd => self.mission.rec.set_win(w.pan(len, now, reach)),
            C::ZoomIn => self.mission.rec.set_win(w.zoom(1. / 1.25, now, reach)),
            C::ZoomOut => self.mission.rec.set_win(w.zoom(1.25, now, reach)),
            C::Fit => {
                let next = Win {
                    len,
                    at: reach + len,
                    follow: false,
                }
                .settle(now, reach, false);
                self.mission.rec.set_win(next);
            }
            // End: to now, following, with the same length.
            C::End => self.mission.rec.set_win(Win::last(len, now, reach)),
            C::Go | C::GoAlt | C::GoMax => {
                self.recorder_act(matches!(cmd, C::GoMax), matches!(cmd, C::GoAlt), false, cx)
            }
            // The lanes that wait in any Host, the longest wait first, around.
            C::NextWaiting => {
                let rec = &self.mission.rec;
                let waits = &rec.board_waits;
                let at = waits.iter().position(|k| Some(k) == rec.board_lit.as_ref());
                let next = waits.get(at.map_or(0, |i| (i + 1) % waits.len().max(1))).cloned();
                self.recorder_light(next);
            }
            // The panel and the board menu belong to Crew.
            C::Panel | C::Menu => {}
            _ => return false,
        }
        true
    }

    /// A Host block's head, framed as Crew frames a Host: its icon and
    /// name, then how many of its sessions wait or its connection's state,
    /// and how many of its lanes hide as quiet.
    fn recorder_host_head(&self, b: &Block, hidden: usize) -> AnyElement {
        let t = self.tokens;
        let status = if b.up {
            (b.waits > 0).then(|| (format!("{} wait", b.waits), t.waiting_text))
        } else {
            Some((b.status.clone(), t.text_3))
        };
        let note = |text: String, ink: u32| {
            div()
                .flex_none()
                .text_size(px(14.))
                .font_weight(FontWeight::NORMAL)
                .text_color(rgb(ink))
                .child(text)
        };
        div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(16.))
            .bg(rgb(t.head))
            .border_t_1()
            .border_b_1()
            .border_color(rgb(t.rule))
            .text_color(rgb(t.text))
            .text_size(px(15.))
            .font_weight(FontWeight::SEMIBOLD)
            .whitespace_nowrap()
            .when(!b.up, |d| d.opacity(0.45))
            .child(
                svg()
                    .path(icons::path(if b.host.is_some() { "host-remote" } else { "host" }))
                    .size(px(20.))
                    .flex_none()
                    .text_color(rgb(t.text)),
            )
            .child(div().min_w_0().truncate().child(b.name.clone()))
            .child(div().flex_1())
            .children(status.map(|(text, ink)| note(text, ink)))
            .when(hidden > 0, |d| d.child(note(format!("{hidden} quiet"), t.text_3)))
            .into_any_element()
    }

    /// In a Host's context: its lanes for the board's window, one element
    /// for each lane, in order.
    fn recorder_lanes(&self, window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = self.tokens;
        let rec = &self.mission.rec;
        let host = self.hosts.shown.clone().unwrap_or_default();
        let now = now_ms() as f64;
        let (start, end) = rec.win.range(now);
        let narrow = f32::from(window.viewport_size().width) < 600.;
        let name_w = if narrow { 72. } else { NAME_W };
        let b = rec.time.get();
        let tw = if b.size.width > px(0.) {
            f32::from(b.size.width)
        } else {
            800.
        };
        let k = f64::from(tw) / (end - start).max(1.);
        let x = |ms: f64| ((ms - start) * k) as f32;
        let least = min_bar(end - start);
        let sel = mix(t.bg, t.text, 0.09);
        let indices: HashMap<&str, usize> = rec
            .lanes
            .iter()
            .enumerate()
            .map(|(i, l)| (l.key.as_str(), i))
            .collect();
        let mut out: Vec<AnyElement> = Vec::new();
        for (index, l) in rec.lanes.iter().enumerate() {
            let worker = l.kind == LaneKind::Worker;
            let lit = rec.lit.as_deref() == Some(l.key.as_str());
            let live = l
                .live
                .as_deref()
                .and_then(|id| self.find(id))
                .map(|i| &self.screens[i].info);
            let band = live.is_some_and(|s| s.state == SessionState::Waiting);
            let rows = rec.rows(l, start, end, now) as f32;
            let h = if worker {
                LANE_H * rows
            } else {
                (if matches!(l.kind, LaneKind::Admiral | LaneKind::Fleet) {
                    56.
                } else {
                    LANE_HEAD
                }) + 24. * (rows - 1.)
            };
            let ground = if lit { sel } else { t.item };
            let name = div()
                .w(px(name_w))
                .flex_none()
                .h_full()
                .flex()
                .items_center()
                .gap(px(if worker { 8. } else { 12. }))
                .pl(px(if worker && !narrow { 64. } else { 12. }))
                .pr(px(16.))
                .border_r_1()
                .border_color(rgb(t.rule))
                .overflow_hidden()
                .whitespace_nowrap()
                .when(band, |d| d.bg(rgb(t.waiting_bg)))
                .children(match l.kind {
                    LaneKind::Worker => Some(
                        svg()
                            .path(icons::path(l.icon))
                            .size(px(13.))
                            .flex_none()
                            .text_color(rgb(icons::agent_color(l.icon)))
                            .into_any_element(),
                    ),
                    // A face with no running Skipper, or a done one, does not move.
                    LaneKind::Admiral if l.face => {
                        Some(self.face_as(None, 40., Life::of_session(live.map(|s| s.state))))
                    }
                    LaneKind::Fleet if l.face => Some(self.face_as(
                        l.scope.as_deref(),
                        40.,
                        Life::of_session(live.map(|s| s.state)),
                    )),
                    LaneKind::Project if l.face => Some(self.face_as(
                        l.scope.as_deref(),
                        36.,
                        Life::of_session(live.map(|s| s.state)),
                    )),
                    _ => None,
                })
                .when(!narrow, |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(if worker { 13. } else { 15. }))
                                    .font_weight(if worker {
                                        FontWeight::NORMAL
                                    } else {
                                        FontWeight::SEMIBOLD
                                    })
                                    .text_color(rgb(if worker { t.text_2 } else { t.text }))
                                    .child(l.name.clone()),
                            )
                            .when(!worker, |d| {
                                // The sum: what needs the person, what failed and what works, in their colors.
                                let mut sum = div()
                                    .flex()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(13.))
                                    .line_height(px(17.))
                                    .text_color(rgb(t.text_3));
                                for (i, (mark, text)) in
                                    rec.sums.get(&l.key).into_iter().flatten().enumerate()
                                {
                                    if i > 0 {
                                        sum = sum.child(div().flex_none().child(" · "));
                                    }
                                    let ink = match mark {
                                        'w' => t.waiting_text,
                                        'f' => t.error_text,
                                        'r' => t.working,
                                        _ => t.text_3,
                                    };
                                    sum = sum.child(
                                        div()
                                            .flex_none()
                                            .text_color(rgb(ink))
                                            .when(*mark != ' ', |d| {
                                                d.font_weight(FontWeight::SEMIBOLD)
                                            })
                                            .child(text.clone()),
                                    );
                                }
                                d.child(sum)
                            }),
                    )
                });
            // The bars: a 1px line while idle, a low mark for a turn, a block for a wait.
            let mut time = div()
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden();
            let foot = if worker { 3. } else { 5. };
            let turn = if worker { 6. } else { TURN };
            for r in &l.runs {
                let Some((_, bx1, segs)) = bar_of(r, start, end, now, tw, least) else {
                    continue;
                };
                for s in segs {
                    let w = (s.x1 - s.x0).max(1.);
                    let seg = div().absolute().left(px(s.x0)).w(px(w));
                    time = time.child(match s.state {
                        St::Idle => seg.bottom(px(foot)).h(px(1.)).bg(rgb(t.rule_strong)),
                        St::Shell => seg
                            .bottom(px(foot))
                            .h(px(1.))
                            .bg(rgb(t.text_3))
                            .opacity(0.5),
                        St::Working => seg
                            .bottom(px(foot))
                            .h(px(turn))
                            .bg(rgb(if s.now {
                                t.working
                            } else {
                                mix(t.item, t.text_3, 0.55)
                            }))
                            .when(s.stalled, |d| d.opacity(0.5)),
                        St::Waiting => seg
                            .top(px(2.))
                            .bottom(px(2.))
                            .bg(rgb(mix(t.item, t.waiting, 0.34)))
                            .border_b_2()
                            .border_color(rgb(t.waiting))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .flex()
                            .items_center()
                            .text_size(px(13.))
                            .text_color(rgb(t.waiting_text))
                            .when(w > 32., |d| d.px(px(8.)).children(s.wait)),
                    });
                }
                // An exit: a short mark at the bar's end. Lost with the daemon: quiet.
                if r.end.is_some() && bx1 > 0. && bx1 < tw {
                    time = time.child(
                        div()
                            .absolute()
                            .left(px(bx1))
                            .bottom(px(FOOT - 3.))
                            .w(px(1.))
                            .h(px(7.))
                            .bg(rgb(if r.lost { t.text_dim } else { t.text_3 })),
                    );
                }
            }
            let row_h = if worker { LANE_H } else { (h - 11.) / rows };
            for m in rec.marks.iter().filter(|m| m.overlaps(start, end, now)) {
                let left = x(m.start);
                if let Some(from) = m
                    .from
                    .as_ref()
                    .and_then(|k| indices.get(k.as_str()).copied())
                    && let Some(&to) = indices.get(m.lane.as_str())
                    && (from.min(to)..=from.max(to)).contains(&index)
                    && from != to
                {
                    let top = if index == from && from < to {
                        h - FOOT
                    } else if index == to && from > to {
                        h / 2.
                    } else {
                        0.
                    };
                    let bottom = if index == to && from < to {
                        h / 2.
                    } else if index == from && from > to {
                        FOOT
                    } else {
                        0.
                    };
                    time = time.child(
                        div()
                            .absolute()
                            .left(px(left))
                            .top(px(top))
                            .bottom(px(bottom))
                            .w(px(1.))
                            .bg(rgb(t.rule_strong)),
                    );
                }
                if m.lane != l.key {
                    continue;
                }
                let right = x(m.end.unwrap_or(now))
                    .max(left + least)
                    .min(x(m.next))
                    .min(tw);
                let left = left.max(0.);
                let width = (right - left).max(1.);
                // A task is one filled block: its ground says how it stands.
                // A hand-off is quieter. Not sent: no ground, a dashed edge.
                let ink = match m.tone {
                    Tone::Ask => t.waiting,
                    Tone::Failed => t.error,
                    Tone::Work => t.working,
                    _ => t.text_3,
                };
                let handoff = m.task.is_handoff();
                let selected = rec.lit.as_ref() == Some(&m.key);
                let (bg, text) = if selected {
                    (mix(mix(t.item, t.text, 0.22), ink, 0.4), t.text)
                } else {
                    match m.tone {
                        Tone::Unsent => (t.item, t.text_3),
                        Tone::Done | Tone::Work if handoff => (mix(t.item, t.text_3, 0.08), t.text_3),
                        Tone::Ask => (t.waiting_bg, t.waiting_text),
                        Tone::Failed => (mix(t.item, t.error, 0.24), t.error_text),
                        Tone::Work => (mix(t.item, t.working, 0.26), t.text),
                        Tone::Done => (mix(t.item, t.text_3, 0.20), t.text_2),
                    }
                };
                let key = card_key(&self.hosts.shown, &m.key);
                let times = format!(
                    "{} to {} · {}",
                    super::clock_time(m.start as u64),
                    super::clock_time(m.end.unwrap_or(now) as u64),
                    duration(m.end.unwrap_or(now) - m.start)
                );
                let label = match m.tone {
                    Tone::Failed => format!("{}  failed", m.title),
                    Tone::Unsent => format!("not sent · {}", m.title),
                    _ => m.title.clone(),
                };
                // The words show whole, or cut with 60px or more of the
                // name. In less room the result icon stands alone.
                let has_result = m.result && m.tone != Tone::Ask;
                let room = width - 16.;
                let title_w = text_w(window, &m.title, 13., FontWeight::MEDIUM, false);
                let beside = if has_result { 22. } else { 0. };
                let words = title_w <= room || room >= 60.;
                let whole = text_w(window, &label, 13., FontWeight::MEDIUM, false) + beside <= room;
                let block = div()
                    .id(SharedString::from(m.key.clone()))
                    .absolute()
                    .left(px(left))
                    .top(px(m.row as f32 * row_h + if worker { 1. } else { 5. }))
                    .h(px(row_h - if worker { 2. } else { 4. }))
                    .w(px(width))
                    .bg(rgb(bg))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .text_color(rgb(text))
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .whitespace_nowrap()
                    .when(!selected, |d| {
                        d.hover(move |s| s.bg(rgb(mix(t.item, ink, 0.34))))
                    })
                    .when(m.tone == Tone::Unsent, |d| {
                        d.border_1().border_dashed().border_color(rgb(t.text_3))
                    })
                    .when(handoff && m.tone == Tone::Work, |d| {
                        d.border_b_1().border_color(rgb(mix(t.item, t.working, 0.6)))
                    })
                    .when(!words && has_result && width >= 18., |d| {
                        d.justify_center().child(
                            svg()
                                .path(icons::path("documents-file"))
                                .size(px(14.))
                                .text_color(rgb(text)),
                        )
                    })
                    .when(words, |d| {
                        d.px(px(8.))
                            .gap(px(8.))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(div().truncate().child(if whole {
                                        label.clone()
                                    } else {
                                        m.title.clone()
                                    }))
                                    .when(row_h >= 40., |d| {
                                        d.child(div().truncate().opacity(0.75).child(times.clone()))
                                    }),
                            )
                            .when(has_result && room - beside >= title_w.min(60.), |d| {
                                d.child(
                                    self.tip(
                                        div().id("rec-result").size(px(14.)).flex_none().child(
                                            svg()
                                                .path(icons::path("documents-file"))
                                                .size(px(14.))
                                                .text_color(rgb(text)),
                                        ),
                                        "Open result",
                                    ),
                                )
                            })
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if this.mission.rec.suppress_click {
                            return;
                        }
                        this.mission.rec.board_lit = Some(key.clone());
                        this.recorder_act(false, false, true, cx);
                        cx.notify();
                    }));
                time = time.child(self.tip(block, format!("{label} · {times}")));
            }
            // The now line: 1px of the text color, over the rows.
            let nx = x(now);
            if nx >= 0. && nx <= tw {
                time = time.child(
                    div()
                        .absolute()
                        .left(px(nx))
                        .top_0()
                        .h_full()
                        .w(px(1.))
                        .bg(rgb(t.text)),
                );
            }
            let key = card_key(&self.hosts.shown, &l.key);
            out.push(
                div()
                    .id(SharedString::from(format!("rec:{host}:{}", l.key)))
                    .h(px(h))
                    .flex_none()
                    .flex()
                    .bg(rgb(ground))
                    .cursor_pointer()
                    .when(!lit, |d| d.hover(|s| s.bg(rgb(mix(t.item, t.text, 0.05)))))
                    // A rule parts the groups. The first lane under a Host's head has none.
                    .when(!worker && index > 0, |d| d.border_t_1().border_color(rgb(t.rule)))
                    .when(lit && self.kbd && !self.input_focused(super::FIELD), |d| {
                        d.border_1().border_color(rgb(t.text_3))
                    })
                    .when(!self.lane_found(l), |d| d.opacity(0.35))
                    .child(self.tip(
                        name.id("name"),
                        format!(
                            "{} · {}",
                            l.name,
                            l.runs.last().map_or("", |r| r.id.as_str())
                        ),
                    ))
                    .child(time)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.input_focus = None;
                        if this.mission.rec.suppress_click {
                            return;
                        }
                        this.mission.rec.board_lit = Some(key.clone());
                        this.recorder_act(false, false, true, cx);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        out
    }

    /// The Recorder: the axis head, then the name column and the timeline.
    pub(super) fn recorder_view(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        // The lines: each Host's head, then its lanes, which that Host draws.
        let blocks = std::mem::take(&mut self.mission.board.blocks);
        let heads = self.mission.rec.heads.clone();
        let mut lines: Vec<AnyElement> = Vec::new();
        for (i, b) in blocks.iter().enumerate() {
            let (head, hidden) = heads.get(i).copied().unwrap_or((false, 0));
            if head {
                lines.push(self.recorder_host_head(b, hidden));
            }
            if let Some(route) = b.route.filter(|_| b.up) {
                let shown: &Context<Self> = cx;
                let lanes = self.with_host(route, |this| this.recorder_lanes(window, shown));
                lines.extend(lanes.unwrap_or_default());
            }
        }
        self.mission.board.blocks = blocks;
        let cx: &Context<Self> = cx;
        let t = self.tokens;
        let rec = &self.mission.rec;
        let now = now_ms() as f64;
        let (start, end) = rec.win.range(now);
        let narrow = f32::from(window.viewport_size().width) < 600.;
        let name_w = if narrow { 72. } else { NAME_W };
        let b = rec.time.get();
        let tw = if b.size.width > px(0.) {
            f32::from(b.size.width)
        } else {
            800.
        };
        let k = f64::from(tw) / (end - start).max(1.);
        let x = |ms: f64| ((ms - start) * k) as f32;

        // The axis: round steps, on the local hour.
        let step = tick_step(end - start);
        let (offset, _) = local(start);
        let mut axis = div().relative().flex_1().h_full().overflow_hidden();
        let mut at = ((start + offset) / step).ceil() * step - offset;
        let mut first = true;
        while at <= end {
            axis = axis.child(
                div()
                    .absolute()
                    .left(px(x(at)))
                    .top_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .pl(px(6.))
                    .border_l_1()
                    .border_color(rgb(t.rule))
                    .font_family("JetBrains Mono")
                    .text_size(px(13.))
                    .text_color(rgb(t.text_3))
                    .whitespace_nowrap()
                    .child(axis_label(at, step, first)),
            );
            first = false;
            at += step;
        }
        let cell = rec.time.clone();
        let head = div()
            .h(px(HEAD_H))
            .flex_none()
            .flex()
            .bg(rgb(t.head))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                div()
                    .w(px(name_w))
                    .flex_none()
                    .h_full()
                    .border_r_1()
                    .border_color(rgb(t.rule))
                    .flex()
                    .items_center()
                    .px(px(16.))
                    .text_size(px(12.))
                    .text_color(rgb(t.text_3))
                    .children(rec.error.clone())
                    .when(rec.error.is_none() && rec.none, |d| {
                        d.child("No session log: the lanes start when this view opened.")
                    }),
            )
            .child(
                axis.child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, _| {
                            if cell.get() != bounds {
                                cell.set(bounds);
                                window.refresh();
                            }
                        },
                    )
                    .absolute()
                    .size_full(),
                ),
            );

        let wheel = cx.entity();
        let body = div()
            .id("recorder-lanes")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&rec.scroll)
            .flex()
            .flex_col()
            .children(lines);
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(rgb(t.item))
            .text_size(px(14.))
            .child(self.navigator(window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .relative()
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| {
                                let wheel = wheel.clone();
                                window.on_mouse_event(move |e: &ScrollEvent, phase, _, cx| {
                                    if phase == gpui::DispatchPhase::Capture
                                        && bounds.contains(&e.position)
                                    {
                                        wheel.update(cx, |this, cx| this.recorder_wheel(e, cx));
                                    }
                                });
                            },
                        )
                        .absolute()
                        .size_full(),
                    )
                    .child(head)
                    .child(body.on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e, _, _| this.lane_press(e)),
                    )),
            )
            .into_any_element()
    }
}
