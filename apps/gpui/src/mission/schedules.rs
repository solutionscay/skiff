//! The Ledger owns the data and editor on each Host. Keep only display
//! values and connection-scoped keys here, never a second copy of the runs.
use super::{FIELD, Which};
use crate::face::motion::Life;
use crate::{
    Keys, Workspace,
    i18n::{self, local, tr},
    settings::schedules::{can_resume, can_run, date_time, when_words},
};
use gpui::{Bounds, Context, FocusHandle, Pixels, ScrollHandle};
use marks::{Kind, Mark, Win};
use skiff_client::{
    ledger,
    schedule::{Summary, cron::Cron},
};
use skiff_core::session::SessionState;
use skiff_host_api::Capability;
use std::{
    cell::{Cell, OnceCell},
    collections::HashMap,
    ops::Range,
    rc::Rc,
};

mod keys;
mod marks;
mod view;

/// Where the window's length is kept between opens.
const SPAN_KEY: &str = "skiff.schedules.span";

#[derive(Clone, PartialEq, Eq)]
struct Key {
    route: u64,
    uid: String,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Section {
    Needs,
    Running,
    Next,
    Paused,
    Completed,
}

impl Section {
    fn title(self) -> &'static str {
        match self {
            Self::Needs => local("Needs you", "Requiere atención", "需要你处理"),
            Self::Running => local("Running now", "En ejecución", "正在运行"),
            Self::Next => local("Up next", "Próximas", "即将运行"),
            Self::Paused => local("Paused", "En pausa", "已暂停"),
            Self::Completed => local("Completed", "Finalizadas", "已完成"),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Open,
    Pause,
    Resume,
    Run,
    Edit,
    AskDelete,
    Delete,
}

impl Action {
    fn label(self) -> &'static str {
        match self {
            Self::Open => local("Open session", "Abrir sesión", "打开会话"),
            Self::Pause => tr("schedules.pause"),
            Self::Resume => tr("schedules.resume"),
            Self::Run => tr("schedules.runNow"),
            Self::Edit => tr("schedules.editDots"),
            Self::AskDelete => tr("schedules.deleteDots"),
            Self::Delete => tr("schedules.delete"),
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct SchedulePick(Key, Action);

struct Item {
    key: Key,
    section: Section,
    name: String,
    scope: String,
    /// When it runs, in words.
    cadence: String,
    detail: String,
    next: String,
    waiting: bool,
    paused: bool,
    can_run: bool,
    can_resume: bool,
    busy: bool,
    session: Option<String>,
    action: Action,
    /// The runs and the due times, oldest first.
    marks: Vec<Mark>,
    /// The time of the pause, in ms.
    pause: Option<f64>,
}

/// A Skipper's lane: its head, and the schedules it runs.
struct Lane {
    route: u64,
    /// `grand`, a project or a `fleet:<name>` scope.
    owner: String,
    name: String,
    life: Life,
    rows: Range<usize>,
}

/// One line of the lanes, top to bottom.
enum Line {
    /// The head of the Host block at this index.
    Host(usize),
    Fault(String),
    /// A lane's head. With one schedule, the head is also its row.
    Lane(usize),
    Row(usize),
}

/// The due times of one schedule, kept for the minute they were made in.
#[derive(PartialEq)]
struct Due {
    cron: String,
    first: Option<i64>,
    from: i64,
    to: i64,
    most: Option<usize>,
    times: Vec<i64>,
}

#[derive(Default)]
pub(super) struct Board {
    rows: Vec<Item>,
    lanes: Vec<Lane>,
    lines: Vec<Line>,
    lit: Option<Key>,
    scroll: ScrollHandle,
    win: Win,
    /// The timeline's place on screen, as the axis measured it.
    time: Rc<Cell<Bounds<Pixels>>>,
    due: HashMap<(u64, String), Due>,
    add: bool,
    add_focus: OnceCell<FocusHandle>,
    list_focus: OnceCell<FocusHandle>,
    query: String,
    sheet_stop: Option<crate::ledger::Stop>,
}

impl Board {
    fn reveal(&self, index: usize) {
        let line = self.lines.iter().position(|line| match line {
            Line::Row(i) => *i == index,
            Line::Lane(l) => self.lanes[*l].rows == (index..index + 1),
            _ => false,
        });
        if let Some(line) = line {
            self.scroll.scroll_to_item(line);
        }
    }

    fn set_win(&mut self, win: Win) {
        if win.week != self.win.week {
            crate::store::set(SPAN_KEY, Some(if win.week { "7d" } else { "1d" }));
        }
        self.win = win;
    }
}

impl Workspace {
    pub(crate) fn open_mission_schedules(&mut self, cx: &mut Context<Self>) {
        // The View command follows a highlighted Ledger schedule on this Host.
        // An open draft already supplies its own selection in settle_schedules.
        if !self.mission.open
            && self.keys == Keys::Ledger
            && self.ledger.stop.is_none()
            && let Some(uid) = self
                .ledger
                .lit
                .as_deref()
                .and_then(|k| k.strip_prefix("sc:"))
        {
            let board = &mut self.mission.schedules;
            board.lit = Some(Key {
                route: self.hosts.generation,
                uid: uid.to_owned(),
            });
            board.add = false;
            board.query.clear();
            self.input_put(FIELD, "");
        }
        self.set_mission_view(Which::Schedules, true, cx);
        self.open_mission(cx);
    }

    fn schedule_unavailable(&self) -> Option<&'static str> {
        if self.hosts.down {
            return Some(tr("hosts.disconnected"));
        }
        if self.remote() {
            let Some(c) = self.ledger_connection() else {
                return Some(tr("hosts.disconnected"));
            };
            if c.hello().require(&Capability::schedules()).is_err() {
                return Some(tr("schedules.notOnHost"));
            }
        }
        None
    }

    pub(super) fn enter_schedules(&mut self, cx: &mut Context<Self>) {
        self.mission.schedules.sheet_stop = None;
        self.mission.schedules.win = Win {
            week: crate::store::get(SPAN_KEY).as_deref() == Some("7d"),
            start: None,
        };
        self.load_schedules(cx);
        for block in self.mission_hosts() {
            if block.up
                && let Some(route) = block.route
                && route != self.hosts.generation
            {
                self.with_host(route, |host| host.load_schedules(cx));
            }
        }
    }

    /// A run can have several children. Prefer the one waiting for input.
    /// A reused pane id, or a row on another daemon, is never a target.
    pub(crate) fn schedule_session(&self, s: &Summary) -> Option<(String, SessionState)> {
        // A previous run can still point to a pane doing unrelated work.
        let run = s.runs.first().filter(|_| s.open)?;
        run.kids
            .iter()
            .chain([&run.row])
            .filter_map(|row| {
                if row.elsewhere || row.socket.as_ref().is_some_and(|v| v != &self.socket) {
                    return None;
                }
                let session = &self.screens[self.find(row.pane_id.as_deref()?)?].info;
                if session.state == SessionState::Done
                    || row.state == "done"
                        && !matches!(session.state, SessionState::Waiting | SessionState::Working)
                    || row.pane_gen.is_some()
                        && ledger::r#gen(session).is_some_and(|g| Some(g) != row.pane_gen)
                {
                    return None;
                }
                Some((session.id.clone(), session.state))
            })
            .max_by_key(|(_, state)| match state {
                SessionState::Waiting => 2,
                SessionState::Working => 1,
                _ => 0,
            })
    }

    pub(crate) fn schedule_open_pick(&self, s: &Summary) -> Option<(&'static str, SchedulePick)> {
        self.schedule_session(s)?;
        let key = Key {
            route: self.hosts.generation,
            uid: s.schedule.uid.clone(),
        };
        Some((Action::Open.label(), SchedulePick(key, Action::Open)))
    }

    fn schedule_item(&self, summary: &Summary, host: &str) -> Item {
        let s = &summary.schedule;
        let session = self.schedule_session(summary);
        let waiting = session
            .as_ref()
            .is_some_and(|(_, state)| *state == SessionState::Waiting);
        let running = summary.open;
        let reason = s.stop_reason.as_deref();
        let error = self.ledger.editor.failure(&s.uid);
        let paused = s.paused_at.is_some();
        let section = if waiting || error.is_some() {
            Section::Needs
        } else if running {
            Section::Running
        } else if matches!(reason, Some("goal" | "limit")) {
            Section::Completed
        } else if matches!(reason, Some("failures" | "error"))
            || !paused && summary.last == Some("failed")
        {
            Section::Needs
        } else if paused {
            Section::Paused
        } else {
            Section::Next
        };
        let busy = self.ledger.editor.busy(&s.uid);
        let can_run = can_run(summary);
        let can_resume = paused && can_resume(summary);
        let action = if session.is_some() {
            Action::Open
        } else if busy || section == Section::Completed || error.is_some() {
            Action::Edit
        } else if can_resume {
            Action::Resume
        } else if section == Section::Needs && can_run {
            Action::Run
        } else if section == Section::Running {
            Action::Pause
        } else {
            Action::Edit
        };
        // A Skipper can check the goal in a different project.
        let skipper =
            (s.target.as_deref() == Some("skipper")).then(|| s.owner.as_deref().unwrap_or("grand"));
        let project = skipper
            .or(s.project.as_deref())
            .or(s.pane.as_deref())
            .unwrap_or(tr("schedules.targetCommand"));
        let target = skipper.map_or_else(
            || project.to_owned(),
            |owner| self.sched_skipper_name(owner),
        );
        let clock24 = !crate::timeset::hour12();
        let mut detail = Vec::new();
        let stop = match reason {
            Some("goal") => Some(local("Goal met", "Objetivo alcanzado", "目标已达成")),
            Some("limit") => Some(local(
                "Run limit reached",
                "Se alcanzó el límite de ejecuciones",
                "已达到运行次数上限",
            )),
            Some("failures") => Some(local(
                "Stopped after failures",
                "Detenida por fallos",
                "因多次失败而停止",
            )),
            Some("error") => Some(local("Check failed", "Falló la comprobación", "检查失败")),
            _ => None,
        };
        if let Some(message) = error.or(stop) {
            detail.push(message.to_owned());
        }
        if s.max_runs.is_some() || s.goal_check.is_some() {
            detail.push(crate::settings::schedules::run_progress(summary));
        }
        if let Some(check) = &s.goal_check {
            let label = if skipper.is_some() && s.project.as_deref().is_some_and(|p| p != project) {
                local(
                    "Until {check} passes in {project}",
                    "Hasta que pase {check} en {project}",
                    "直到 {check} 在 {project} 中通过",
                )
            } else {
                local(
                    "Until {check} passes",
                    "Hasta que pase {check}",
                    "直到 {check} 通过",
                )
            };
            detail.push(i18n::fill(
                label,
                &[
                    ("check", check),
                    ("project", s.project.as_deref().unwrap_or_default()),
                ],
            ));
        }
        if !s.continuous {
            detail.push(when_words(&s.cron, &summary.when, clock24));
        } else if section != Section::Next {
            detail.push(local("Continuous", "Continua", "连续运行").to_owned());
        }
        if let Some(check) = &s.last_check {
            detail.push(check.lines().next().unwrap_or_default().to_owned());
        }
        let next = if paused || reason.is_some() {
            String::new()
        } else {
            s.next_at
                .as_deref()
                .and_then(|at| date_time(at, clock24))
                .or_else(|| summary.next.clone())
                .unwrap_or_default()
        };
        Item {
            key: Key {
                route: self.hosts.generation,
                uid: s.uid.clone(),
            },
            name: s.name.clone(),
            scope: format!("{target} · {host}"),
            cadence: if s.continuous {
                local("Continuous", "Continua", "连续运行").to_owned()
            } else {
                when_words(&s.cron, &summary.when, clock24)
            },
            section,
            waiting,
            paused,
            can_run,
            can_resume,
            busy,
            action,
            next,
            detail: detail.join(" · "),
            session: session.map(|(id, _)| id),
            marks: Vec::new(),
            pause: s.paused_at.as_deref().and_then(marks::ms),
        }
    }

    /// The lane of a schedule: the Skipper that runs it, else the Skipper of
    /// its project, else Admiral.
    fn schedule_owner(s: &Summary) -> &str {
        let s = &s.schedule;
        if s.target.as_deref() == Some("skipper") {
            s.owner.as_deref().unwrap_or("grand")
        } else {
            s.project.as_deref().unwrap_or("grand")
        }
    }

    /// The runs the Ledger has, then the due times to the window's end.
    /// A paused or stopped schedule has no due time.
    fn schedule_marks(
        &self,
        summary: &Summary,
        (start, end): (f64, f64),
        now: f64,
        cache: &mut HashMap<(u64, String), Due>,
    ) -> Vec<Mark> {
        let s = &summary.schedule;
        let mut out = marks::past(summary, now);
        if s.paused_at.is_some() || s.stop_reason.is_some() || s.continuous || end <= now {
            return out;
        }
        let minute = |ms: f64| (ms / 60_000.).floor() as i64 * 60;
        let mut due = Due {
            cron: s.cron.clone(),
            first: s
                .next_at
                .as_deref()
                .and_then(skiff_client::schedule::cron::parse_utc),
            from: minute(now.max(start)),
            to: minute(end),
            most: s.max_runs.map(|max| (max - s.run_count).max(0) as usize),
            times: Vec::new(),
        };
        let key = (self.hosts.generation, s.uid.clone());
        match cache.get(&key) {
            Some(old)
                if (&old.cron, old.first, old.from, old.to, old.most)
                    == (&due.cron, due.first, due.from, due.to, due.most) => {}
            _ => {
                if let Ok(cron) = Cron::parse(&due.cron) {
                    due.times = marks::due(&cron, due.first, due.from, due.to, due.most);
                }
                cache.insert(key.clone(), due);
            }
        }
        out.extend(cache[&key].times.iter().map(|t| {
            let at = *t as f64 * 1000.;
            Mark {
                kind: Kind::Scheduled,
                start: at,
                end: at,
            }
        }));
        out
    }

    pub(super) fn settle_schedules(&mut self) {
        let blocks = self.mission_hosts();
        let query = self.input_text(FIELD).trim().to_lowercase();
        let now = crate::mission::now_ms() as f64;
        let range = self.mission.schedules.win.range(now);
        let mut cache = std::mem::take(&mut self.mission.schedules.due);
        let multi = blocks.len() > 1;
        let mut rows: Vec<Item> = Vec::new();
        let mut lanes: Vec<Lane> = Vec::new();
        let mut lines = Vec::new();
        let mut live = Vec::new();
        for (index, block) in blocks.iter().enumerate() {
            let host = &block.name;
            let Some(route) = block.route.filter(|_| block.up) else {
                lines.push(Line::Host(index));
                continue;
            };
            if multi {
                lines.push(Line::Host(index));
            }
            let read = self.with_host(route, |this| {
                let editor = &this.ledger.editor;
                if let Some(message) = this.schedule_unavailable().or(editor.read_error.as_deref())
                {
                    return Err(message.to_owned());
                }
                let mut found = Vec::new();
                for s in &editor.list {
                    let mut row = this.schedule_item(s, host);
                    if !query.is_empty()
                        && !super::matches(
                            &query,
                            &super::join(&[
                                &row.name,
                                &row.scope,
                                &row.cadence,
                                &row.detail,
                                &row.next,
                                row.section.title(),
                            ]),
                        )
                    {
                        continue;
                    }
                    row.marks = this.schedule_marks(s, range, now, &mut cache);
                    let owner = Self::schedule_owner(s);
                    let name = if owner == "grand" {
                        this.main_name.clone()
                    } else {
                        owner.strip_prefix("fleet:").unwrap_or(owner).to_owned()
                    };
                    let state = if owner == "grand" {
                        this.screens
                            .iter()
                            .find(|s| s.info.coordinator)
                            .map(|s| s.info.state)
                    } else {
                        this.skipper_of(owner).map(|i| this.screens[i].info.state)
                    };
                    found.push((owner.to_owned(), name, Life::of_session(state), row));
                }
                Ok(found)
            });
            let mut found = match read {
                Some(Ok(found)) => found,
                Some(Err(message)) => {
                    lines.push(Line::Fault(format!("{host} · {message}")));
                    continue;
                }
                None => continue,
            };
            // Admiral first, then the Skippers by name.
            found.sort_by(|a, b| {
                (a.0 != "grand")
                    .cmp(&(b.0 != "grand"))
                    .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
                    .then_with(|| a.0.cmp(&b.0))
                    .then_with(|| a.3.name.to_lowercase().cmp(&b.3.name.to_lowercase()))
            });
            for (owner, name, life, row) in found {
                live.push((route, row.key.uid.clone()));
                let at = rows.len();
                rows.push(row);
                match lanes.last_mut() {
                    Some(lane) if lane.route == route && lane.owner == owner => {
                        lane.rows.end = at + 1
                    }
                    _ => lanes.push(Lane {
                        route,
                        owner,
                        name,
                        life,
                        rows: at..at + 1,
                    }),
                }
            }
        }
        // The lanes of the Host blocks follow their heads, in block order.
        let mut placed = Vec::new();
        let mut next_lane = 0;
        for line in lines {
            let route = match &line {
                Line::Host(i) => blocks[*i].route.filter(|_| blocks[*i].up),
                _ => None,
            };
            placed.push(line);
            if let Some(route) = route {
                while lanes.get(next_lane).is_some_and(|l| l.route == route) {
                    push_lane(&mut placed, &lanes, next_lane);
                    next_lane += 1;
                }
            }
        }
        for lane in next_lane..lanes.len() {
            push_lane(&mut placed, &lanes, lane);
        }
        cache.retain(|key, _| live.contains(key));
        self.mission.board.blocks = blocks;
        let unavailable = self.schedule_unavailable().is_some();
        let board = &mut self.mission.schedules;
        board.due = cache;
        if board.query != query {
            board.query = query;
            board.scroll = ScrollHandle::new();
            board.lit = None;
            board.add = false;
        }
        if let Some(page) = self.ledger.editor.page() {
            board.add = page.is_none();
            board.lit = page.map(|uid| Key {
                route: self.hosts.generation,
                uid: uid.to_owned(),
            });
        } else {
            board.sheet_stop = None;
            if unavailable {
                board.add = false;
            }
            if !rows.iter().any(|r| Some(&r.key) == board.lit.as_ref()) {
                board.lit = rows.first().map(|r| r.key.clone());
            }
        }
        board.rows = rows;
        board.lanes = lanes;
        board.lines = placed;
    }
}

/// A lane's lines: its head, then a row for each schedule when it has more than one.
fn push_lane(lines: &mut Vec<Line>, lanes: &[Lane], lane: usize) {
    lines.push(Line::Lane(lane));
    let rows = lanes[lane].rows.clone();
    if rows.len() > 1 {
        lines.extend(rows.map(Line::Row));
    }
}
