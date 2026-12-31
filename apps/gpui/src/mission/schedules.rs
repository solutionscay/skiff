//! The Ledger owns the data and editor on each Host. Keep only display
//! values and connection-scoped keys here, never a second copy of the runs.
use super::{FIELD, Which};
use crate::{
    Keys, Workspace,
    i18n::{self, local, tr},
    settings::schedules::{can_resume, can_run, date_time, when_words},
};
use gpui::{Context, FocusHandle, ScrollHandle};
use skiff_client::{
    ledger,
    schedule::{Summary, cron},
};
use skiff_core::session::SessionState;
use skiff_host_api::Capability;
use std::cell::OnceCell;

mod keys;
mod view;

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
    badge: Option<(String, u32)>,
    detail: String,
    next: String,
    time: Option<i64>,
    continuous: bool,
    waiting: bool,
    paused: bool,
    can_run: bool,
    can_resume: bool,
    busy: bool,
    session: Option<String>,
    action: Action,
}

#[derive(Default)]
pub(super) struct Board {
    rows: Vec<Item>,
    faults: Vec<String>,
    lit: Option<Key>,
    scroll: ScrollHandle,
    // Recheck the selected row when opening the sheet changes the row height.
    compact: Option<bool>,
    add: bool,
    add_focus: OnceCell<FocusHandle>,
    list_focus: OnceCell<FocusHandle>,
    query: String,
    sheet_stop: Option<crate::ledger::Stop>,
}

const COMPACT_WIDTH: f32 = 760.;
const SECTION_HEIGHT: f32 = 40.;

fn row_height(compact: bool) -> f32 {
    if compact { 92. } else { 56. }
}

impl Board {
    fn reveal(&self, index: usize) {
        let heads = self.rows[..=index]
            .chunk_by(|a, b| a.section == b.section)
            .count();
        let item = index + heads + self.faults.len();
        if index == 0 && self.faults.is_empty() {
            self.scroll.scroll_to_top_of_item(0);
        } else {
            self.scroll.scroll_to_item(item);
        }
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
            board.compact = None;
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
            badge: self
                .projects
                .iter()
                .find(|p| p.name == project)
                .map(|p| (p.short.clone(), self.project_color(Some(p)))),
            section,
            waiting,
            paused,
            can_run,
            can_resume,
            busy,
            action,
            continuous: s.continuous,
            time: s.next_at.as_deref().and_then(cron::parse_utc),
            next,
            detail: detail.join(" · "),
            session: session.map(|(id, _)| id),
        }
    }

    pub(super) fn settle_schedules(&mut self) {
        let blocks = self.mission_hosts();
        let query = self.input_text(FIELD).trim().to_lowercase();
        let mut rows = Vec::new();
        let mut faults = Vec::new();
        for block in &blocks {
            let host = &block.name;
            let Some(route) = block.route.filter(|_| block.up) else {
                faults.push(format!("{host} · {}", block.status));
                continue;
            };
            self.with_host(route, |this| {
                let editor = &this.ledger.editor;
                if let Some(message) = this.schedule_unavailable().or(editor.read_error.as_deref())
                {
                    faults.push(format!("{host} · {message}"));
                    return;
                }
                for s in &editor.list {
                    let row = this.schedule_item(s, host);
                    if query.is_empty()
                        || super::matches(
                            &query,
                            &super::join(&[
                                &row.name,
                                &row.scope,
                                &row.detail,
                                &row.next,
                                row.section.title(),
                            ]),
                        )
                    {
                        rows.push(row);
                    }
                }
            });
        }
        rows.sort_by(|a, b| {
            a.section
                .cmp(&b.section)
                .then_with(|| b.waiting.cmp(&a.waiting))
                // Continuous work has no timestamp. It is due on the next tick.
                .then_with(|| {
                    (b.section == Section::Next && b.continuous)
                        .cmp(&(a.section == Section::Next && a.continuous))
                })
                .then_with(|| a.time.unwrap_or(i64::MAX).cmp(&b.time.unwrap_or(i64::MAX)))
                .then_with(|| a.name.cmp(&b.name))
        });
        self.mission.board.blocks = blocks;
        let unavailable = self.schedule_unavailable().is_some();
        let board = &mut self.mission.schedules;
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
        board.faults = faults;
    }
}
