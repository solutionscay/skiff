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
//! The name column stays in place; the timeline shows the window. A window
//! that ends at now follows at a fixed scale. The window's length is kept
//! for the next open.
//!
//! Here so far: the lanes, their state bars, the axis, the now line, the
//! window's keys and wheel, the lit lane and its pane. The navigator strip
//! over the axis, the ledger's task blocks with their send lines, and the
//! sums under a head are not here yet.
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
};

use gpui::{
    AnyElement, Bounds, Context, FontWeight, MouseButton, Pixels, ScrollHandle, ScrollEvent,
    SharedString, Window, canvas, div, prelude::*, px, rgb, svg,
};
use skiff_core::session::{SessionInfo, SessionState};

use super::{Which, layout::BoardCommand, layout::Dir, now_ms};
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
        Win { len: clamp_len(len, now, reach), at: now, follow: true }
    }

    /// A window after a move: an end at now, past it, or within 10% of the
    /// length from now follows. `back`: the person moved it back, so it
    /// stops following. No start before the reach.
    fn settle(self, now: f64, reach: f64, back: bool) -> Win {
        let len = clamp_len(self.len, now, reach);
        let at = self.at.max(reach + len).min(now);
        if at >= now || (!back && at >= now - 0.1 * len) {
            Win { len, at: now, follow: true }
        } else {
            Win { len, at, follow: false }
        }
    }

    fn pan(self, ms: f64, now: f64, reach: f64) -> Win {
        let at = if self.follow { now } else { self.at };
        Win { at: at + ms, ..self }.settle(now, reach, ms < 0.)
    }

    /// The window `f` times as long. A following window keeps following; another keeps its middle.
    fn zoom(self, f: f64, now: f64, reach: f64) -> Win {
        let len = clamp_len(self.len * f, now, reach);
        if self.follow {
            return Win { len, at: now, follow: true };
        }
        Win { len, at: self.at + (len - self.len) / 2., follow: false }.settle(now, reach, false)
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
    if span / 6. / HOUR <= 8. { 6. * HOUR } else { (span / DAY / 8.).ceil() * DAY }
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
    if step >= DAY {
        return date;
    }
    let time = if step < MIN {
        format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec)
    } else {
        super::clock_time(at as u64)
    };
    let midnight = tm.tm_hour == 0 && tm.tm_min == 0 && tm.tm_sec == 0;
    if midnight || (first && step >= HOUR) { format!("{date} {time}") } else { time }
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
    runs: Vec<Run>,
    /// The session that runs on the lane now.
    live: Option<String>,
    /// The scope has a Skipper in the data, so the head shows a face.
    face: bool,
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
}

/// Reads skiffd's session log for `[from, to]`: the sessions that overlap
/// it, each transition in it, and each session's last one before it.
/// `Ok(None)`: this skiffd keeps no log.
fn read_log(file: PathBuf, from: f64, to: f64) -> Result<Option<Log>, String> {
    if !file.is_file() {
        return Ok(None);
    }
    let fail = |e: rusqlite::Error| e.to_string();
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let db = rusqlite::Connection::open_with_flags(&file, flags).map_err(fail)?;
    db.busy_timeout(std::time::Duration::from_secs(2)).map_err(fail)?;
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
            "SELECT session, at, state, cause, msg FROM transitions \
             WHERE at >= ?1 AND at <= ?2 ORDER BY at DESC LIMIT {READ_MAX}"
        ))
        .map_err(fail)?;
    let mut rows: Vec<LogRow> = q.query_map([a, b], row).map_err(fail)?.filter_map(Result::ok).collect();
    rows.reverse();
    // Each session's state at the window's start: its last row before it.
    let mut q = db
        .prepare(
            "SELECT session, at, state, cause, msg FROM transitions \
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
    Ok(Some(Log { from, to, sessions, rows: before, days }))
}

pub struct Recorder {
    win: Win,
    /// The lit lane's key.
    lit: Option<String>,
    /// The session the board opened on, for the first light.
    focus: Option<String>,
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
            win: Win { len: HOUR, at: 0., follow: true },
            lit: None,
            focus: None,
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

    /// The view shows, following. `focus`: the session to light.
    pub fn opened(&mut self, focus: Option<String>) {
        let now = now_ms() as f64;
        let kept = crate::store::get(LEN_KEY).and_then(|v| v.parse::<f64>().ok()).unwrap_or(HOUR);
        self.win = Win::last(kept, now, now - LOG_DAYS * DAY);
        self.opened = now;
        self.focus = focus;
        self.lit = None;
        self.seen.clear();
        self.log = None;
        self.read_at = 0.;
    }

    /// The reach: the start of the session log's retention.
    fn reach(&self, now: f64) -> f64 {
        match self.log.as_ref().map(|l| l.days) {
            Some(d) if d > 0. => now - d * DAY,
            Some(_) => {
                let oldest = self.log.as_ref().and_then(|l| l.sessions.first()).map_or(now, |s| s.started);
                oldest.min(now - LOG_DAYS * DAY)
            }
            None => now - LOG_DAYS * DAY,
        }
    }

    fn set_win(&mut self, w: Win) {
        self.win = w;
        crate::store::set(LEN_KEY, Some(&format!("{}", w.len.round())));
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
        || s.was.as_ref().is_some_and(|w| s.foreground_program.as_deref() != Some(w.agent.as_str()))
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
            Some(St::Working) if s.program_status.as_ref().is_some_and(|p| p.stalled) => Some("stalled".into()),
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
    stalled: bool,
    /// It runs to now.
    now: bool,
}

/// A session's bar at the window's scale. `tw`: the timeline's width in px.
/// The bar starts at the session's start and ends at its exit, else at now.
/// A span narrower than 1 px merges into its neighbor; a wait keeps 2 px.
fn bar_of(r: &Run, start: f64, end: f64, now: f64, tw: f32, least: f32) -> Option<(f32, f32, Vec<Seg>)> {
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
            Some(prev) if prev.state == s.state && prev.stalled == s.stalled && s.state != St::Waiting => {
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
    /// The heads in the tree's order: Admiral, each fleet with its projects, the other projects.
    fn recorder_groups(&self) -> Vec<(String, LaneKind, String)> {
        let mut out = vec![("grand".to_owned(), LaneKind::Admiral, self.main_name.clone())];
        let mut fleets: Vec<&str> = Vec::new();
        for p in self.projects.iter().filter(|p| self.shows(p)) {
            if let Some(f) = p.fleet.as_deref()
                && !fleets.contains(&f)
            {
                fleets.push(f);
            }
        }
        for f in fleets {
            out.push((format!("fleet:{f}"), LaneKind::Fleet, f.to_owned()));
            for p in self.projects.iter().filter(|p| self.shows(p) && p.fleet.as_deref() == Some(f)) {
                out.push((p.name.clone(), LaneKind::Project, p.name.clone()));
            }
        }
        for p in self.projects.iter().filter(|p| self.shows(p) && p.fleet.is_none()) {
            out.push((p.name.clone(), LaneKind::Project, p.name.clone()));
        }
        out
    }

    /// Every lane the data can show, in the tree's order: a head for each
    /// group, a lane for each Skipper scope with its sessions one after the
    /// other, and one for each worker agent session. A plain shell gets none.
    fn build_lanes(&self) -> Vec<Lane> {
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
                run: Run { key, id: s.id.clone(), start: s.started, end: s.ended, lost: false, points: Vec::new() },
                actor: s.actor.clone(),
                agent: s.agent.clone(),
                name: s.name.clone(),
                cwd: s.cwd.clone(),
                live: None,
            });
        }
        // A transition belongs to the session with its id and the newest start at or before it.
        for tr in rec.log.iter().flat_map(|l| &l.rows) {
            let Some(i) = infos
                .iter()
                .enumerate()
                .filter(|(_, x)| x.run.id == tr.session && x.run.start <= tr.at)
                .max_by(|a, b| a.1.run.start.total_cmp(&b.1.run.start))
                .map(|(i, _)| i)
            else {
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
            run.points.push(Pt { at: tr.at, state: Some(state), cause: tr.cause.clone(), msg: tr.msg.clone() });
        }
        let has_log = rec.log.is_some();
        for (si, sc) in self.screens.iter().enumerate() {
            let s = &sc.info;
            let key = run_key(&s.id, s.started_at as f64);
            let i = *by_key.entry(key.clone()).or_insert_with(|| {
                // With no log, the view knows a session's states from the time it opened.
                let start = if has_log { s.started_at as f64 } else { (s.started_at as f64).max(rec.opened) };
                infos.push(Info {
                    run: Run { key, id: s.id.clone(), start, end: None, lost: false, points: Vec::new() },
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
            let Some(obs) = rec.seen.get(&info.run.key) else { continue };
            let last_log = info.run.points.last().map(|p| p.at).unwrap_or(f64::NEG_INFINITY);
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
                info.run.points.push(Pt { at: p.at.max(last_log), ..p.clone() });
            }
            info.run.points.sort_by(|a, b| a.at.total_cmp(&b.at));
        }

        let groups = self.recorder_groups();
        let mut lanes: Vec<Lane> = Vec::new();
        let head = |lanes: &mut Vec<Lane>, scope: &str, kind: LaneKind, name: &str, order: usize| -> usize {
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
                        runs: Vec::new(),
                        live: None,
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
        let tasked: HashSet<String> = self
            .mission_rows()
            .into_iter()
            .filter(|r| r.kind == "task")
            .filter_map(|r| r.pane_id)
            .collect();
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
            // A plain shell gets no lane: only a program that is an agent, a pane a task joins, or an agent's session.
            let known = |a: &str| {
                icons::agent_id_kind(a, a) != "other"
                    || self.agents.iter().flatten().any(|g| {
                        g.id == a || g.command.split_whitespace().next() == Some(a)
                    })
            };
            let agentic = info.agent.as_deref().is_some_and(known)
                || tasked.contains(&info.run.id)
                || live.is_some_and(|s| {
                    s.role == skiff_core::session::Role::Agent
                        || s.was.is_some()
                        || !matches!(icons::agent_kind(s), "shell" | "other")
                });
            if !agentic {
                continue;
            }
            // Under its project's Skipper by folder; with none, under Other.
            let project = self
                .place(std::path::Path::new(&info.cwd))
                .map(|pl| self.projects[pl.project].name.clone());
            let group = project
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
                            runs: Vec::new(),
                            live: None,
                            face: false,
                        });
                        lanes.len() - 1
                    }
                });
            let (group, order) = (lanes[group].key.clone(), lanes[group].order);
            let name = live.map(|s| self.card_name(s)).or(info.name).unwrap_or_default();
            lanes.push(Lane {
                key: format!("w:{}", info.run.key),
                kind: LaneKind::Worker,
                group,
                order,
                scope: None,
                name,
                agent: live.map(|s| icons::agent_kind(s).to_owned()).or(info.agent),
                live: live.map(|s| s.id.clone()),
                runs: vec![info.run],
                face: false,
            });
        }
        // The tree's order: the groups in order, each head first, then its workers, oldest first.
        lanes.sort_by(|a, b| {
            let first = |l: &Lane| l.runs.first().map_or(0., |r| r.start);
            a.order
                .cmp(&b.order)
                .then((a.kind == LaneKind::Worker).cmp(&(b.kind == LaneKind::Worker)))
                .then(first(a).total_cmp(&first(b)))
                .then_with(|| a.key.cmp(&b.key))
        });
        lanes
    }

    /// Each frame while the Recorder shows: what the view saw, the read of the log, and the lanes.
    pub(super) fn recorder_settle(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let now = now_ms() as f64;
        // The states the open view sees, for the time the log does not hold yet.
        for sc in &self.screens {
            let s = &sc.info;
            let p = live_point(s, now);
            let list = self.mission.rec.seen.entry(run_key(&s.id, s.started_at as f64)).or_default();
            match list.last() {
                Some(last) if last.state.is_none() || same(last, &p) => {}
                _ => list.push(p),
            }
        }
        let reach = self.mission.rec.reach(now);
        let (start, end) = self.mission.rec.win.range(now);
        // One read for the window when it moved out of what was read, and one every 5 s while it follows.
        let rec = &mut self.mission.rec;
        let held = rec.log.as_ref().is_some_and(|l| l.from <= start && (l.to >= end.min(now) || rec.win.follow));
        let stale = rec.win.follow && now - rec.read_at > 5. * SEC;
        if !rec.reading && !rec.none && (!held || stale || rec.read_at == 0.) {
            rec.reading = true;
            rec.read_at = now;
            let file = skiff_core::state::session_log_path();
            let span = end - start;
            let (from, to) = ((start - span).max(reach), end + span);
            self.bg(
                cx,
                move || read_log(file, from, to),
                |this, got, _| {
                    let rec = &mut this.mission.rec;
                    rec.reading = false;
                    match got {
                        Ok(Some(log)) => {
                            rec.log = Some(log);
                            rec.error = None;
                        }
                        Ok(None) => rec.none = true,
                        Err(e) => rec.error = Some(e),
                    }
                },
            );
        }
        // The lanes for the window: each lane with a session that overlaps it,
        // and the head of each group with a worker that does.
        let all = self.build_lanes();
        let overlaps = |l: &Lane| l.runs.iter().any(|r| r.start <= end && r.end.unwrap_or(now) >= start);
        let mut set: HashSet<String> = HashSet::new();
        for l in &all {
            if overlaps(l) {
                set.insert(l.key.clone());
                if l.kind == LaneKind::Worker {
                    set.insert(l.group.clone());
                }
            }
        }
        let q = self.input_text(super::FIELD).trim().to_owned();
        let lanes: Vec<Lane> = all.into_iter().filter(|l| set.contains(&l.key)).collect();
        let rec = &mut self.mission.rec;
        rec.lanes = lanes;
        let _ = q;
        // The first light: the session the board opened on, else the first lane.
        if !rec.lit.as_ref().is_some_and(|k| rec.lanes.iter().any(|l| l.key == *k)) {
            let focus = rec.focus.take();
            rec.lit = rec
                .lanes
                .iter()
                .find(|l| focus.is_some() && l.live == focus)
                .or(rec.lanes.first())
                .map(|l| l.key.clone());
        }
        // A following window draws again as time passes.
        if rec.win.follow {
            let every = (rec.win.len / 600.).max(SEC);
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(every as u64))
                    .await;
                let _ = this.update(cx, |view, cx| {
                    if view.mission.open && view.mission.which == Which::Recorder {
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    /// The lane passes the search: its name, its program and its state.
    fn lane_found(&self, l: &Lane) -> bool {
        let q = self.input_text(super::FIELD).trim();
        if q.is_empty() {
            return true;
        }
        let state = l
            .live
            .as_deref()
            .and_then(|id| self.find(id))
            .map(|i| format!("{:?}", self.screens[i].info.state))
            .unwrap_or_default();
        super::matches(q, &format!("{} {} {state}", l.name, l.agent.as_deref().unwrap_or_default()))
    }

    fn recorder_light(&mut self, key: Option<String>) {
        let rec = &mut self.mission.rec;
        let Some(i) = key.as_ref().and_then(|k| rec.lanes.iter().position(|l| l.key == *k)) else {
            return;
        };
        rec.lit = key;
        rec.scroll.scroll_to_item(i);
    }

    /// The lit lane's pane: its live session.
    fn recorder_go(&mut self, max: bool) {
        let rec = &self.mission.rec;
        let live = rec
            .lit
            .as_ref()
            .and_then(|k| rec.lanes.iter().find(|l| l.key == *k))
            .and_then(|l| l.live.clone());
        if let Some(id) = live.filter(|id| self.find(id).is_some()) {
            self.close_mission(Some(id), max);
        }
    }

    /// The Recorder's own commands. `false`: the board runs it.
    pub(super) fn recorder_run(&mut self, cmd: BoardCommand, _: &mut Context<Self>) -> bool {
        use BoardCommand as C;
        let now = now_ms() as f64;
        let reach = self.mission.rec.reach(now);
        let w = self.mission.rec.win;
        let len = w.len;
        let step = |this: &mut Self, dir: i32| {
            let rec = &this.mission.rec;
            let n = rec.lanes.len() as i32;
            if n == 0 {
                return;
            }
            let at = rec.lit.as_ref().and_then(|k| rec.lanes.iter().position(|l| l.key == *k));
            let next = at.map_or(0, |i| (i as i32 + dir).clamp(0, n - 1)) as usize;
            let key = rec.lanes[next].key.clone();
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
                let next = Win { len, at: reach + len, follow: false }.settle(now, reach, false);
                self.mission.rec.set_win(next);
            }
            // End: to now, following, with the same length.
            C::End => self.mission.rec.set_win(Win::last(len, now, reach)),
            C::Go | C::GoAlt => self.recorder_go(false),
            C::GoMax => self.recorder_go(true),
            C::NextWaiting => {
                let rec = &self.mission.rec;
                let waits: Vec<&Lane> = rec
                    .lanes
                    .iter()
                    .filter(|l| {
                        l.live.as_deref().and_then(|id| self.find(id)).is_some_and(|i| {
                            self.screens[i].info.state == SessionState::Waiting
                        })
                    })
                    .collect();
                let at = waits.iter().position(|l| Some(&l.key) == rec.lit.as_ref());
                let next = waits.get(at.map_or(0, |i| (i + 1) % waits.len().max(1))).map(|l| l.key.clone());
                self.recorder_light(next);
            }
            // The panel and the board menu belong to Crew.
            C::Panel | C::Menu => {}
            _ => return false,
        }
        true
    }

    /// The Recorder: the axis head, then the name column and the timeline.
    pub(super) fn recorder_view(&self, _: &Window, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let rec = &self.mission.rec;
        let now = now_ms() as f64;
        let (start, end) = rec.win.range(now);
        let b = rec.time.get();
        let tw = if b.size.width > px(0.) { f32::from(b.size.width) } else { 800. };
        let k = f64::from(tw) / (end - start).max(1.);
        let x = |ms: f64| ((ms - start) * k) as f32;
        let least = min_bar(end - start);
        let sel = mix(t.bg, t.text, 0.09);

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
                    .w(px(NAME_W))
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

        let mut body = div()
            .id("recorder-lanes")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&rec.scroll)
            .flex()
            .flex_col();
        for l in &rec.lanes {
            let worker = l.kind == LaneKind::Worker;
            let lit = rec.lit.as_deref() == Some(l.key.as_str());
            let live = l.live.as_deref().and_then(|id| self.find(id)).map(|i| &self.screens[i].info);
            let band = live.is_some_and(|s| s.state == SessionState::Waiting);
            let h = if worker { LANE_H } else { LANE_HEAD };
            let ground = if lit { sel } else { t.item };
            let name = div()
                .w(px(NAME_W))
                .flex_none()
                .h_full()
                .flex()
                .items_center()
                .gap(px(if worker { 8. } else { 12. }))
                .pl(px(if worker { 64. } else { 12. }))
                .pr(px(16.))
                .border_r_1()
                .border_color(rgb(t.rule))
                .overflow_hidden()
                .whitespace_nowrap()
                .when(band, |d| d.bg(rgb(t.waiting_bg)))
                .children(match l.kind {
                    LaneKind::Worker => Some(
                        svg()
                            .path(icons::path(match l.agent.as_deref() {
                                Some(a) => icons::agent_id_kind(a, a),
                                None => "shell",
                            }))
                            .size(px(14.))
                            .flex_none()
                            .text_color(rgb(icons::agent_color(l.agent.as_deref().unwrap_or_default())))
                            .into_any_element(),
                    ),
                    // A face with no running Skipper, or a done one, does not move.
                    LaneKind::Admiral if l.face => Some(self.face_as(None, 40., Life::of_session(live.map(|s| s.state)))),
                    LaneKind::Fleet if l.face => Some(self.face_as(l.scope.as_deref(), 40., Life::of_session(live.map(|s| s.state)))),
                    LaneKind::Project if l.face => Some(self.face_as(l.scope.as_deref(), 36., Life::of_session(live.map(|s| s.state)))),
                    _ => None,
                })
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(if worker { 13. } else { 15. }))
                        .font_weight(if worker { FontWeight::NORMAL } else { FontWeight::SEMIBOLD })
                        .text_color(rgb(if worker { t.text_2 } else { t.text }))
                        .child(l.name.clone()),
                )
                .children(live.and_then(|s| self.state_mark(s)));
            // The bars: a 1px line while idle, a low mark for a turn, a block for a wait.
            let mut time = div().relative().flex_1().min_w_0().h_full().overflow_hidden();
            for r in &l.runs {
                let Some((_, bx1, segs)) = bar_of(r, start, end, now, tw, least) else {
                    continue;
                };
                for s in segs {
                    let w = (s.x1 - s.x0).max(1.);
                    let seg = div().absolute().left(px(s.x0)).w(px(w));
                    time = time.child(match s.state {
                        St::Idle => seg.bottom(px(FOOT)).h(px(1.)).bg(rgb(t.rule_strong)),
                        St::Shell => seg.bottom(px(FOOT)).h(px(1.)).bg(rgb(t.text_3)).opacity(0.5),
                        St::Working => seg
                            .bottom(px(FOOT))
                            .h(px(TURN))
                            .bg(rgb(if s.now { t.working } else { mix(t.item, t.text_3, 0.55) }))
                            .when(s.stalled, |d| d.opacity(0.5)),
                        St::Waiting => seg
                            .top(px(2.))
                            .bottom(px(2.))
                            .bg(rgb(mix(t.item, t.waiting, 0.34)))
                            .border_b_2()
                            .border_color(rgb(t.waiting)),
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
            // The now line: 1px of the text color, over the rows.
            let nx = x(now);
            if nx >= 0. && nx <= tw {
                time = time.child(div().absolute().left(px(nx)).top_0().h_full().w(px(1.)).bg(rgb(t.text)));
            }
            let key = l.key.clone();
            body = body.child(
                div()
                    .id(SharedString::from(format!("rec:{}", l.key)))
                    .h(px(h))
                    .flex_none()
                    .flex()
                    .bg(rgb(ground))
                    .cursor_pointer()
                    .when(!lit, |d| d.hover(|s| s.bg(rgb(mix(t.item, t.text, 0.05)))))
                    .when(!worker, |d| d.border_t_1().border_color(rgb(t.rule)))
                    .when(!self.lane_found(l), |d| d.opacity(0.35))
                    .child(name)
                    .child(time)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.input_focus = None;
                        this.recorder_light(Some(key.clone()));
                        this.recorder_go(false);
                        cx.notify();
                    })),
            );
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(rgb(t.item))
            .text_size(px(14.))
            .child(head)
            .child(body)
            // Shift+wheel moves the window in time, Ctrl+wheel changes its length.
            .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                let m = e.modifiers;
                if !(m.shift || m.control || m.platform) {
                    return;
                }
                let d = e.delta.pixel_delta(px(40.));
                let dy = f64::from(f32::from(if d.y == px(0.) { d.x } else { d.y }));
                let now = now_ms() as f64;
                let rec = &mut this.mission.rec;
                let (reach, w) = (rec.reach(now), rec.win);
                let tw = f64::from(f32::from(rec.time.get().size.width)).max(1.);
                let next = if m.shift {
                    w.pan(-dy / tw * w.len, now, reach)
                } else {
                    w.zoom((-dy * 0.0015).exp(), now, reach)
                };
                rec.set_win(next);
                cx.stop_propagation();
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.input_focus = None))
            .into_any_element()
    }
}
