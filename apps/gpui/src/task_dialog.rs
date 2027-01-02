//! Send task… and New session in project…: two dialogs of the prompt's Kit
//! shell. Each value comes from a picker: To, Project and Task type are Kit
//! Combobox pickers (`pick_box`), Worktree a Kit Select, the task a Kit
//! Textarea. The sends go through the `skiff` CLI, on this computer or on
//! the Host (`task_send@1`), as `skiff_client::send` says.
use std::path::PathBuf;

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, px, rgb,
};
use skiff_client::{
    host::data,
    send::{self, To},
};
use skiff_core::session::{Role, SessionState};
use skiff_host_api::{Capability, Error, Request, TaskDelivery, TaskReport, TaskTo};

use crate::{
    Workspace, i18n,
    i18n::tr,
    inputs::{Look, OptionRow, Pick, RowMark},
    prompt::stop,
    worktrees,
};

/// Send task… and New session in project… are on. Off: no menu item,
/// palette command, key or F1 row opens them, and their two keys are free.
/// The code stays for the release that turns them on.
pub const ENABLED: bool = false;

/// The keymap actions that open the two dialogs.
pub const ACTIONS: [&str; 2] = ["send-task", "new-session-in-project"];

/// The search fields of the pickers, and the task field.
pub const K_TO: &str = "task.to";
pub const K_PROJECT: &str = "task.project";
pub const K_TYPE: &str = "task.type";
pub const K_TEXT: &str = "task.text";
/// The Worktree Select's key, as `settings_pick` gets it.
const K_WORKTREE: &str = "task.worktree";
/// The triggers of the pickers: stops of the dialog.
const TO_STOP: &str = "task.to.stop";
const PROJECT_STOP: &str = "task.project.stop";
const TYPE_STOP: &str = "task.type.stop";
/// The foot's second button: Replace its task.
const REPLACE: &str = "dialog.replace";
/// After a lost start: Start another session.
const START_AGAIN: &str = "dialog.start-again";

/// The picker fields of the two dialogs.
pub fn picks(field: &str) -> bool {
    matches!(field, K_TO | K_PROJECT | K_TYPE)
}

/// The dialog's own fields.
pub fn owns(field: &str) -> bool {
    field.starts_with("task.")
}

/// Where a task goes.
#[derive(Clone, PartialEq)]
pub enum Target {
    /// A session, by id. Admiral is one too.
    Session(String),
    /// A project or fleet Skipper, by owner key: a project, or `fleet:NAME`.
    Skipper(String),
}

impl Target {
    fn value(&self) -> String {
        match self {
            Target::Session(id) => format!("s:{id}"),
            Target::Skipper(key) => format!("k:{key}"),
        }
    }

    fn of(value: &str) -> Option<Self> {
        let (kind, rest) = value.split_once(':')?;
        match kind {
            "s" => Some(Target::Session(rest.to_owned())),
            "k" => Some(Target::Skipper(rest.to_owned())),
            _ => None,
        }
    }
}

pub enum Mode {
    Send { to: Option<Target> },
    New { project: String, worktree: PathBuf, kind: String },
}

pub struct Dialog {
    pub mode: Mode,
    /// The last send's error.
    error: Option<String>,
    busy: bool,
    /// Input reached the pane but the row changed. Only closing clears this draft.
    locked: bool,
    /// A picker's list closed: its trigger takes the keys back.
    pub refocus: Option<&'static str>,
    /// A task row the last send made, not delivered: Send sends it again.
    pending: Option<Pending>,
    /// The Host operation of this draft. A retry after an unknown result
    /// asks for the same one, so the Host never runs it twice.
    op: Option<String>,
    /// The last Host send got no answer: the next Send only asks its state.
    uncertain: bool,
    /// The Host lost a start: To is empty until the person picks its
    /// session, or starts another with these values.
    lost_new: Option<NewValues>,
}

/// A New session draft's values, kept for Start another session.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct NewValues {
    project: String,
    worktree: PathBuf,
    kind: String,
}

/// How a poll ended, as the dialog reads it.
enum Outcome {
    Report(TaskReport),
    /// A definite error: nothing runs, the next Send is a new send.
    Refused(String),
    /// No report: the operation may run; only its state may be asked.
    Unknown(String),
    Lost,
}

fn outcome_of(poll: data::TaskPoll) -> Outcome {
    match poll {
        data::TaskPoll::Report(r) => Outcome::Report(r),
        data::TaskPoll::Refused(e) => Outcome::Refused(host_line(&e)),
        data::TaskPoll::Unknown(_) => Outcome::Unknown(tr("gpui.taskUnknown").to_owned()),
        data::TaskPoll::Lost => Outcome::Lost,
    }
}

/// The dialog after the Host lost a send. A lost start picks no session:
/// To is empty, and the person picks the session it made or starts another.
/// A lost send keeps its recipient.
fn after_lost(mode: &Mode) -> (Mode, Option<NewValues>) {
    match mode {
        Mode::New { project, worktree, kind } => (
            Mode::Send { to: None },
            Some(NewValues { project: project.clone(), worktree: worktree.clone(), kind: kind.clone() }),
        ),
        Mode::Send { to } => (Mode::Send { to: to.clone() }, None),
    }
}

/// A task row the last send made, not delivered, as the dialog shows it:
/// Send again goes only while the row still goes there with this text.
#[derive(Clone, PartialEq)]
pub(crate) struct Pending {
    uid: String,
    pane: String,
    generation: Option<i64>,
    text: String,
}

/// What the Replace button showed: its target and the exact tasks. The
/// click replaces these or nothing.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Shown {
    target: String,
    pending: Option<String>,
    held: Vec<String>,
}

/// The click may replace: the dialog still shows the same target and the
/// same tasks it showed when it drew the button.
fn same_selection(shown: &Shown, now: Option<&Shown>) -> bool {
    now.is_some_and(|n| {
        let (mut a, mut b) = (shown.held.clone(), n.held.clone());
        a.sort();
        b.sort();
        n.target == shown.target && n.pending == shown.pending && a == b && !a.is_empty()
    })
}

/// Why Send is off, from the live sessions and ledger.
struct Fault {
    line: String,
    /// The person's tasks that hold the session: Replace can take them.
    held: Vec<String>,
}

/// What a submission runs.
enum Work {
    Send { to: To, text: String, replace: bool, confirmed: Vec<String> },
    Start { worktree: PathBuf, kind: String, task: Option<String> },
}

/// A new operation id for a Host send: unique on this client.
fn new_op() -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default();
    format!("{t:x}-{}-{n:x}", std::process::id())
}

/// The typed Host error as one line for the person.
fn host_line(e: &Error) -> String {
    match e {
        Error::Conflict { message }
        | Error::Invalid { message }
        | Error::OperationFailed { message }
        | Error::NotFound { message }
        | Error::Permission { message } => message.clone(),
        Error::TimedOut | Error::TransportLost => tr("gpui.taskUnknown").to_owned(),
        other => other.to_string(),
    }
}

/// The `skiff` CLI beside this app.
fn cli() -> Result<PathBuf, String> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join("skiff")))
        .filter(|p| p.is_file())
        .ok_or_else(|| tr("gpui.cliMissing").to_owned())
}

fn run_local(socket: &std::path::Path, work: Work) -> TaskReport {
    let cli = match cli() {
        Ok(c) => c,
        Err(e) => return TaskReport { error: Some(e), ..Default::default() },
    };
    match work {
        Work::Send { to, text, replace, confirmed } => send::send(&cli, socket, &to, &text, replace, &confirmed),
        Work::Start { worktree, kind, task } => send::start(&cli, socket, &worktree, &kind, task.as_deref()),
    }
}

fn host_request(op: String, work: Work) -> Request {
    match work {
        Work::Send { to, text, replace, confirmed } => Request::TaskSend {
            op,
            to: match to {
                To::Session { id, generation } => TaskTo::Session { session: id, generation },
                To::Skipper(scope) => TaskTo::Skipper { scope },
                To::Task { uid, pane, generation } => TaskTo::Task { uid, pane, generation },
            },
            task: text,
            replace,
            confirmed,
        },
        Work::Start { worktree, kind, task } => Request::TaskStart { op, worktree: worktree.display().to_string(), task_type: kind, task },
    }
}

impl Workspace {
    // ---- Open ----

    /// Send task…: To starts on the highlighted session, else the focused
    /// pane's, else the highlighted Skipper. On a project or worktree row
    /// it is empty.
    pub fn open_send_task(&mut self, cx: &mut Context<Self>) {
        if self.hosts.down {
            return;
        }
        let row = self.current.clone().unwrap_or_default();
        let to = if let Some(id) = row.strip_prefix("session:") {
            self.send_target_of(id)
        } else if let Some(pin) = self.skipper_without_session(&row) {
            // A stopped Skipper's row: its Skipper, which the hand-off starts.
            pin.1.map(Target::Skipper)
        } else if row == crate::side::AGENT_KEY || row.starts_with("pin:") {
            // A stopped Admiral, or a row with no Skipper to send to: no pick.
            None
        } else if row.starts_with("project:") || self.projects.iter().any(|p| worktrees(p).iter().any(|w| w.path.as_os_str() == row.as_str())) {
            None
        } else {
            self.active.clone().and_then(|id| self.send_target_of(&id))
        };
        self.open_task_dialog(Mode::Send { to }, cx);
    }

    /// New session in project…: Project and Worktree start on the
    /// highlighted row, Task type on the last one used.
    pub fn open_new_in_project(&mut self, cx: &mut Context<Self>) {
        if self.hosts.down {
            return;
        }
        let (worktree, project) = match self.target_worktree() {
            Some((cwd, _, Some(p))) => (cwd, p),
            _ => {
                let Some(p) = self.projects.iter().find(|p| !p.closed && !p.worktrees.is_empty()) else {
                    return;
                };
                (p.worktrees[0].path.clone(), p.name.clone())
            }
        };
        let kind = crate::store::get("task_dialog_type").unwrap_or_default();
        self.open_task_dialog(Mode::New { project, worktree, kind }, cx);
    }

    fn open_task_dialog(&mut self, mode: Mode, cx: &mut Context<Self>) {
        self.ctx = None;
        self.inputs_clear("task.");
        for key in [K_TO, K_PROJECT, K_TYPE] {
            self.input_set(key, "", false);
        }
        self.input_set(K_TEXT, "", true);
        self.task_dialog = Some(Dialog { mode, error: None, busy: false, locked: false, refocus: None, pending: None, op: None, uncertain: false, lost_new: None });
        // The task types come with the schedules' read.
        self.load_schedules(cx);
        self.input_focus = Some(K_TEXT.to_owned());
        if matches!(&self.task_dialog, Some(Dialog { mode: Mode::Send { to: None }, .. })) {
            self.input_focus = None;
            if let Some(d) = &mut self.task_dialog {
                d.refocus = Some(TO_STOP);
            }
        }
    }

    pub fn close_task_dialog(&mut self) {
        if self.task_dialog.as_ref().is_some_and(|d| d.busy) {
            return;
        }
        self.task_dialog = None;
        self.inputs_clear("task.");
    }

    /// A session as a send target: a Skipper's session is its Skipper.
    fn send_target_of(&self, id: &str) -> Option<Target> {
        let s = &self.screens[self.screens.iter().position(|s| s.info.id == id)?].info;
        if s.state == SessionState::Done || s.peek {
            return None;
        }
        if s.coordinator {
            return Some(Target::Session(s.id.clone()));
        }
        if let Some(scope) = Self::skipper_scope(s) {
            return Some(Target::Skipper(scope.to_owned()));
        }
        (s.role == Role::Agent).then(|| Target::Session(s.id.clone()))
    }

    // ---- Rules ----

    /// Remote Hosts send through `task_send@1`. `None`: it can send.
    fn task_host_fault(&self) -> Option<String> {
        if !self.remote() {
            return None;
        }
        let ok = self
            .ledger_connection()
            .is_some_and(|c| c.hello().require(&Capability::task_send()).is_ok());
        (!ok).then(|| tr("gpui.taskHostCannot").to_owned())
    }

    /// Why Send is off now, read from the live sessions and ledger: a
    /// session that holds tasks of the person's, or one that works or
    /// waits. A Skipper never blocks: a busy one keeps the hand-off pending.
    fn task_fault(&self) -> Option<Fault> {
        if let Some(line) = self.task_host_fault() {
            return Some(Fault { line, held: Vec::new() });
        }
        let d = self.task_dialog.as_ref()?;
        if let Some(p) = &d.pending
            && let Some(line) = self.pending_fault(p)
        {
            return Some(Fault { line, held: Vec::new() });
        }
        let Mode::Send { to: Some(Target::Session(id)) } = &d.mode else { return None };
        self.session_fault(id, d.pending.as_ref().map(|p| p.uid.as_str()))
    }

    /// Send again goes only to the session the row names, started when the
    /// row was added. Until the session list shows that session, or when it
    /// shows another start, Send again is off.
    fn pending_fault(&self, p: &Pending) -> Option<String> {
        // The insert said where the row goes. Without that, nothing can be
        // checked: the person picks a recipient again.
        if p.pane.is_empty() || p.generation.is_none() {
            return Some(tr("gpui.taskNoSnapshot").to_owned());
        }
        // The row goes to the session To shows, or the retry is off.
        let shown = match &self.task_dialog.as_ref()?.mode {
            Mode::Send { to: Some(Target::Session(id)) } => Some(id.clone()),
            Mode::Send { to: Some(Target::Skipper(key)) } => self.skipper_of(key).map(|i| self.screens[i].info.id.clone()),
            _ => None,
        };
        match shown {
            Some(id) if id != p.pane => return Some(tr("gpui.taskMoved").to_owned()),
            Some(_) => {}
            None => return Some(tr("gpui.taskVerifying").to_owned()),
        }
        let live = self.screens.iter().map(|s| &s.info).find(|s| s.id == p.pane);
        match live {
            Some(s) if skiff_client::ledger::r#gen(s) == p.generation => None,
            Some(s) => Some(i18n::arg("gpui.taskRestarted", "name", self.card_name(s))),
            None => Some(tr("gpui.taskVerifying").to_owned()),
        }
    }

    fn session_fault(&self, id: &str, pending: Option<&str>) -> Option<Fault> {
        let Some(s) = self.screens.iter().map(|s| &s.info).find(|s| s.id == id) else {
            return Some(Fault { line: tr("gpui.taskSessionGone").to_owned(), held: Vec::new() });
        };
        let name = self.card_name(s);
        let held: Vec<&skiff_client::ledger::Row> = send::held(self.ledger.rows(), id)
            .into_iter()
            .filter(|r| Some(r.uid.as_str()) != pending)
            .collect();
        if !held.is_empty() {
            // Every task Replace would close, by its title.
            let tasks = held
                .iter()
                .map(|r| format!("“{}”", r.title.clone().unwrap_or_else(|| r.task.lines().next().unwrap_or_default().to_owned())))
                .collect::<Vec<_>>()
                .join(", ");
            let key = if held.len() == 1 { "gpui.taskHeld" } else { "gpui.taskHeldMany" };
            let line = i18n::fill(tr(key), &[("name", &name), ("tasks", &tasks), ("n", &held.len().to_string())]);
            return Some(Fault { line, held: held.iter().map(|r| r.uid.clone()).collect() });
        }
        let line = match s.state {
            SessionState::Working => i18n::arg("gpui.taskWorking", "name", &name),
            SessionState::Waiting => i18n::arg("gpui.taskWaiting", "name", &name),
            _ => return None,
        };
        Some(Fault { line, held: Vec::new() })
    }

    /// The main button is off: a value is missing, a send runs, or the
    /// target refuses now. The last send's error does not count.
    pub(crate) fn task_unavailable(&self) -> bool {
        let Some(d) = &self.task_dialog else { return false };
        if d.busy || d.locked || self.task_fault().is_some() {
            return true;
        }
        match &d.mode {
            Mode::Send { to } => to.is_none() || d.pending.is_none() && self.input_text(K_TEXT).trim().is_empty(),
            Mode::New { project, kind, .. } => project.is_empty() || kind.is_empty() || !self.task_type_ok(kind),
        }
    }

    /// The task field takes no edit while a send runs, or while a task row
    /// of the draft waits to be sent again.
    pub(crate) fn task_field_locked(&self, key: &str) -> bool {
        key == K_TEXT && self.task_dialog.as_ref().is_some_and(|d| d.busy || d.locked || d.pending.is_some())
    }

    /// The draft changed: a new send, with no last error and no operation.
    pub(crate) fn task_edited(&mut self) {
        if let Some(d) = &mut self.task_dialog
            && !d.busy && !d.locked
        {
            d.error = None;
            d.op = None;
            d.uncertain = false;
        }
    }

    fn task_type_ok(&self, kind: &str) -> bool {
        self.ledger.editor.task_types().iter().flatten().any(|x| x.name == kind && x.error.is_none())
    }

    // ---- Pickers ----

    /// The rows of a picker of the dialog.
    pub(crate) fn task_pick_options(&self, field: &str) -> Vec<OptionRow> {
        let Some(d) = &self.task_dialog else { return Vec::new() };
        match (&d.mode, field) {
            (Mode::Send { to }, K_TO) => self.task_targets(to.as_ref()),
            (Mode::New { kind, .. }, K_TYPE) => self
                .ledger
                .editor
                .task_types()
                .iter()
                .flatten()
                .filter(|x| x.error.is_none())
                .map(|x| OptionRow {
                    label: x.name.clone(),
                    value: x.name.clone(),
                    hint: match &x.model {
                        Some(m) => format!("{} · {m}", x.agent),
                        None => x.agent.clone(),
                    },
                    selected: x.name == *kind,
                    mark: Some(RowMark::Agent { agent: x.agent.clone(), command: x.command.clone() }),
                    ..Default::default()
                })
                .collect(),
            (Mode::New { project, .. }, K_PROJECT) => {
                let remote = self.remote();
                let mut rows: Vec<OptionRow> = Vec::new();
                let open = self.projects.iter().filter(|p| !p.closed && !p.worktrees.is_empty());
                let (current, rest): (Vec<_>, Vec<_>) = open.partition(|p| p.name == *project);
                for (group, list) in [(tr("gpui.current"), current), (tr("schedules.group.projects"), rest)] {
                    rows.extend(list.into_iter().map(|p| OptionRow {
                        label: p.name.clone(),
                        value: p.name.clone(),
                        hint: if remote { p.path.display().to_string() } else { crate::view::short_path(&p.path) },
                        selected: p.name == *project,
                        group: group.to_owned(),
                        mark: Some(RowMark::Project(p.name.clone())),
                        ..Default::default()
                    }));
                }
                rows
            }
            _ => Vec::new(),
        }
    }

    /// Sessions, then Skippers. The current row's session comes first.
    fn task_targets(&self, to: Option<&Target>) -> Vec<OptionRow> {
        let t = self.tokens;
        let word = |s: &skiff_core::session::SessionInfo| -> (String, u32) {
            match s.state {
                SessionState::Working => (tr("skippers.wordWorking").to_owned(), t.working),
                SessionState::Waiting => (tr("skippers.wordNeeds").to_owned(), t.waiting_text),
                _ => (tr("skippers.wordIdle").to_owned(), t.text_3),
            }
        };
        let mut sessions: Vec<&skiff_core::session::SessionInfo> = self
            .screens
            .iter()
            .map(|s| &s.info)
            .filter(|s| {
                s.role == Role::Agent
                    && !s.peek
                    && !s.coordinator
                    && s.skipper.is_none()
                    && s.state != SessionState::Done
            })
            .collect();
        let first = to.and_then(|t| match t {
            Target::Session(id) => Some(id.as_str()),
            Target::Skipper(_) => None,
        });
        sessions.sort_by_key(|s| Some(s.id.as_str()) != first);
        let mut rows: Vec<OptionRow> = sessions
            .into_iter()
            .map(|s| {
                let place = self.session_place(s).map(|pl| {
                    let p = &self.projects[pl.project];
                    let w = worktrees(p)[pl.worktree];
                    (p.name.clone(), w.branch.clone().unwrap_or_else(|| crate::base_name(&w.path)))
                });
                let target = Target::Session(s.id.clone());
                OptionRow {
                    label: self.card_name(s),
                    value: target.value(),
                    hint: place.as_ref().map(|(p, w)| format!("{p} · {w}")).unwrap_or_default(),
                    selected: to == Some(&target),
                    group: tr("gpui.taskSessions").to_owned(),
                    mark: place.map(|(p, _)| RowMark::Project(p)),
                    state: Some(word(s)),
                    ..Default::default()
                }
            })
            .collect();
        // Admiral, when it runs, then each project and fleet Skipper.
        if let Some(a) = self.screens.iter().map(|s| &s.info).find(|s| s.coordinator && s.state != SessionState::Done) {
            let target = Target::Session(a.id.clone());
            rows.push(OptionRow {
                label: self.main_name.clone(),
                value: target.value(),
                selected: to == Some(&target),
                group: tr("gpui.taskSkippers").to_owned(),
                face: Some("grand".into()),
                state: Some(word(a)),
                ..Default::default()
            });
        }
        for (key, _, name) in self.sched_skippers().into_iter().filter(|c| c.0 != "grand") {
            let target = Target::Skipper(key.clone());
            let state = match self.sched_skipper_live(&key) {
                Some(s) => word(s),
                None => (tr("skippers.wordOff").to_owned(), t.text_3),
            };
            rows.push(OptionRow {
                label: name,
                value: target.value(),
                selected: to == Some(&target),
                group: tr("gpui.taskSkippers").to_owned(),
                face: Some(key),
                state: Some(state),
                ..Default::default()
            });
        }
        rows
    }

    /// A pick in a picker of the dialog.
    pub(crate) fn task_pick(&mut self, field: &str, value: &str) {
        let Some(d) = &mut self.task_dialog else { return };
        if d.locked { return }
        match (&mut d.mode, field) {
            (Mode::Send { to }, K_TO) => *to = Target::of(value),
            (Mode::New { project, worktree, .. }, K_PROJECT) => {
                // A new project starts on its main worktree.
                if *project != value
                    && let Some(p) = self.projects.iter().find(|p| p.name == value)
                {
                    *project = p.name.clone();
                    *worktree = p.worktrees.iter().find(|w| w.is_main).or(p.worktrees.first()).map(|w| w.path.clone()).unwrap_or_default();
                }
            }
            (Mode::New { kind, .. }, K_TYPE) => *kind = value.to_owned(),
            _ => {}
        }
        d.refocus = Some(match field {
            K_TO => TO_STOP,
            K_PROJECT => PROJECT_STOP,
            _ => TYPE_STOP,
        });
        // Another target or project is another send. A picked recipient
        // ends the lost start's choice.
        d.pending = None;
        d.lost_new = None;
        self.task_edited();
    }

    /// A picker's list closed: the keys go back to its trigger.
    pub(crate) fn task_pick_closed(&mut self, field: &str) {
        if let Some(d) = &mut self.task_dialog {
            d.refocus = Some(match field {
                K_TO => TO_STOP,
                K_PROJECT => PROJECT_STOP,
                _ => TYPE_STOP,
            });
        }
    }

    /// The Worktree Select's pick.
    pub(crate) fn task_select(&mut self, key: &str, value: &str) {
        if key != K_WORKTREE {
            return;
        }
        if let Some(Dialog { mode: Mode::New { worktree, .. }, .. }) = &mut self.task_dialog {
            *worktree = PathBuf::from(value);
        }
        self.task_edited();
    }

    // ---- Send ----

    /// What the Replace button shows now: the target and the held tasks.
    fn replace_shown(&self) -> Option<Shown> {
        let d = self.task_dialog.as_ref()?;
        let Mode::Send { to: Some(target) } = &d.mode else { return None };
        let f = self.task_fault()?;
        (!f.held.is_empty()).then(|| Shown { target: target.value(), pending: d.pending.as_ref().map(|p| p.uid.clone()), held: f.held })
    }

    /// Replace its task(s): the click carries what the button showed. A
    /// selection that changed since then replaces nothing; the dialog draws
    /// again and asks for a new click.
    fn task_replace(&mut self, shown: Shown, cx: &mut Context<Self>) {
        if self.task_dialog.as_ref().is_some_and(|d| d.locked) { return }
        if !same_selection(&shown, self.replace_shown().as_ref()) {
            if let Some(d) = &mut self.task_dialog {
                d.error = Some(tr("gpui.taskReplaceChanged").to_owned());
            }
            return;
        }
        self.task_run(Some(shown.held), cx);
    }

    /// Ctrl+Enter, Send or Start.
    pub fn task_submit(&mut self, replace: bool, cx: &mut Context<Self>) {
        if replace {
            // Only the Replace button replaces, with the tasks it showed.
            return;
        }
        self.task_run(None, cx);
    }

    /// One send. `confirmed`: Replace, with the tasks the person saw; the
    /// CLI refuses under the pane lock when the pane holds any other set.
    fn task_run(&mut self, confirmed: Option<Vec<String>>, cx: &mut Context<Self>) {
        let Some(d) = &self.task_dialog else { return };
        if d.busy || d.locked || self.task_host_fault().is_some() {
            return;
        }
        let replace = confirmed.is_some();
        if !replace && self.task_unavailable() {
            return;
        }
        let confirmed = confirmed.unwrap_or_default();
        let text = self.input_text(K_TEXT).trim().to_owned();
        let conn = if self.remote() { self.ledger_connection().cloned() } else { None };
        if self.remote() && conn.is_none() {
            return;
        }
        // An unknown result: ask the Host for that send's state, never send it again.
        if let (Some(c), true, Some(op)) = (&conn, d.uncertain, d.op.clone()) {
            let (c, rt) = (c.clone(), self.rt.clone());
            if let Some(d) = &mut self.task_dialog {
                d.busy = true;
                d.error = None;
            }
            self.bg(
                cx,
                move || outcome_of(rt.block_on(data::task_status(&c, &op))),
                |this, outcome: Outcome, cx| {
                    this.task_outcome(outcome);
                    cx.notify();
                },
            );
            return;
        }
        let work = match (&d.mode, &d.pending) {
            (Mode::Send { to: Some(_) }, Some(p)) => Work::Send {
                to: To::Task { uid: p.uid.clone(), pane: p.pane.clone(), generation: p.generation },
                text: p.text.clone(),
                replace,
                confirmed,
            },
            (Mode::Send { to: Some(target) }, None) => {
                let to = match target {
                    // The exact session the dialog checked: its id and start.
                    Target::Session(id) => To::Session {
                        id: id.clone(),
                        generation: self.screens.iter().map(|s| &s.info).find(|s| s.id == *id).and_then(skiff_client::ledger::r#gen),
                    },
                    Target::Skipper(key) => To::Skipper(
                        self.sched_skippers().into_iter().find(|c| c.0 == *key).map_or_else(|| key.clone(), |c| c.1),
                    ),
                };
                Work::Send { to, text, replace, confirmed }
            }
            (Mode::New { worktree, kind, .. }, _) => {
                crate::store::set("task_dialog_type", Some(kind));
                Work::Start { worktree: worktree.clone(), kind: kind.clone(), task: (!text.is_empty()).then_some(text) }
            }
            (Mode::Send { to: None }, _) => return,
        };
        let socket = PathBuf::from(&self.socket);
        let rt = self.rt.clone();
        let Some(d) = &mut self.task_dialog else { return };
        d.busy = true;
        d.error = None;
        let op = conn.is_some().then(|| d.op.get_or_insert_with(new_op).clone());
        self.bg(
            cx,
            move || match (conn, op) {
                (Some(c), Some(op)) => outcome_of(rt.block_on(data::task_run(&c, host_request(op, work)))),
                _ => Outcome::Report(run_local(&socket, work)),
            },
            |this, outcome: Outcome, cx| {
                this.task_outcome(outcome);
                cx.notify();
            },
        );
    }

    /// How a Host send ended. Only a report or a refusal of the first
    /// submission is known: the op goes. An unknown end keeps the op, and
    /// the next Send asks only its state.
    fn task_outcome(&mut self, outcome: Outcome) {
        let Some(d) = &mut self.task_dialog else { return };
        d.busy = false;
        match outcome {
            Outcome::Report(r) => {
                d.op = None;
                d.uncertain = false;
                self.task_done(r);
            }
            Outcome::Refused(line) => {
                d.op = None;
                d.uncertain = false;
                d.error = Some(line);
            }
            Outcome::Unknown(line) => {
                d.uncertain = true;
                d.error = Some(line);
            }
            Outcome::Lost => {
                let (mode, lost_new) = after_lost(&d.mode);
                d.error = Some(tr(if lost_new.is_some() { "gpui.taskLostStart" } else { "gpui.taskLost" }).to_owned());
                d.mode = mode;
                d.lost_new = lost_new;
                d.op = None;
                d.uncertain = false;
                d.pending = None;
            }
        }
    }

    /// Start another session: back to the lost start's values, as a new send.
    fn task_start_again(&mut self) {
        let Some(d) = &mut self.task_dialog else { return };
        if !matches!(d.mode, Mode::Send { to: None }) || d.pending.is_some() || d.op.is_some() || d.busy {
            return;
        }
        let Some(v) = d.lost_new.take() else { return };
        d.mode = Mode::New { project: v.project, worktree: v.worktree, kind: v.kind };
        d.error = None;
        d.op = None;
    }

    /// A send or a start ended. What it made is kept: a session it started
    /// opens, a task row that waits is sent again by the next Send, and the
    /// draft stays while nothing went in.
    fn task_done(&mut self, report: TaskReport) {
        let Some(d) = &self.task_dialog else { return };
        let delivered = matches!(report.delivery, TaskDelivery::Sent | TaskDelivery::Blocked) && report.error.is_none();
        let started = report.session.clone();
        let plain_start = matches!(d.mode, Mode::New { .. }) && started.is_some() && report.task.is_none() && report.error.is_none();
        if let Some(id) = &started {
            self.task_show = Some(id.clone());
        }
        if delivered || plain_start {
            self.close_task_dialog();
            self.task_show_new();
            return;
        }
        let text = self.input_text(K_TEXT).trim().to_owned();
        let Some(d) = &mut self.task_dialog else { return };
        // A session that started: the rest of the draft goes to it.
        if let Some(id) = started {
            d.mode = Mode::Send { to: Some(Target::Session(id)) };
        }
        if matches!(report.delivery, TaskDelivery::Sent | TaskDelivery::Blocked) {
            d.locked = true;
            d.error = report.error;
            return;
        }
        if report.changed {
            // The waiting row or its session changed: nothing went, and Send asks again.
            d.pending = None;
        } else if report.delivery == TaskDelivery::Pending {
            // The row's pane and start, as the Host's ledger has them. The
            // uid stays while the session list catches up; Send again waits
            // until that session can be checked.
            let kept = d.pending.take();
            d.pending = match (report.task.clone(), kept) {
                (Some(uid), Some(k)) if k.uid == uid => Some(k),
                (Some(uid), _) => Some(Pending { uid, pane: report.pane.clone().unwrap_or_default(), generation: report.generation, text }),
                (None, k) => k,
            };
        }
        d.error = Some(match &report.error {
            Some(e) => e.clone(),
            None => tr("gpui.taskNotDelivered").to_owned(),
        });
        self.task_show_new();
    }

    /// A session New session in project… started: it shows once skiffd lists it.
    pub(crate) fn task_show_new(&mut self) {
        let Some(id) = self.task_show.clone() else { return };
        if self.screens.iter().any(|s| s.info.id == id) {
            self.task_show = None;
            self.show_session(&id);
            self.keys = crate::Keys::Terminal;
        }
    }

    // ---- Keys ----

    /// A key while the dialog is open. False: the field with the keys types it.
    pub(crate) fn task_key(&mut self, key: &str, m: gpui::Modifiers, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // Ctrl+Enter confirms from any field: Enter in the task adds a line.
        if key == "enter" && (m.control || m.platform) && !m.alt {
            self.task_submit(false, cx);
            return true;
        }
        let Some(name) = self.input_focus.clone().filter(|n| owns(n)) else {
            // A trigger or a button has the keys. The Kit took Enter, Tab and Escape.
            match key {
                "escape" => self.dialog_cancel(),
                "enter" => self.dialog_enter(window, cx),
                "tab" => self.dialog_tab(m.shift, window, cx),
                _ => {}
            }
            return true;
        };
        let open = self.choices_open(&name);
        let bare = !m.control && !m.alt && !m.platform;
        match key {
            "escape" if !open => {
                self.dialog_cancel();
                true
            }
            "tab" if bare && !open => {
                self.input_blur(window, cx);
                self.dialog_tab(m.shift, window, cx);
                true
            }
            _ => self.input_key(key, m, window, cx),
        }
    }

    // ---- View ----

    fn task_label(&self, words: &str) -> AnyElement {
        div()
            .h(px(20.))
            .flex_none()
            .flex()
            .items_center()
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(self.tokens.text_2))
            .child(words.to_owned())
            .into_any_element()
    }

    fn task_picker(&self, field: &str, stop_name: &'static str, label: &str, search: &str, pick: (Option<AnyElement>, String, String, bool), width: f32, cx: &Context<Self>) -> AnyElement {
        let (lead, value, hint, empty) = pick;
        let p = Pick {
            lead,
            value,
            hint,
            empty,
            handle: stop(stop_name, cx),
            mark: None,
            lit: false,
            width,
            front: true,
            disabled: self.task_dialog.as_ref().is_some_and(|d| d.busy || d.locked),
        };
        div()
            .h(px(32.))
            .w_full()
            // The Combobox confirms Ctrl+Enter on its trigger: here it is the dialog's send.
            .capture_action(cx.listener(|this, a: &gpui::base::actions::Confirm, _, cx| {
                if a.secondary {
                    this.task_submit(false, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(self.pick_box(field, label, search, p, cx))
            .into_any_element()
    }

    fn task_text_box(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let look = Look { mono: false, size: 13., medium: false };
        div()
            .id("task-text")
            .w_full()
            .min_h(px(96.))
            .max_h(px(14. * 18. + 16.))
            .overflow_y_scroll()
            .px(px(11.))
            .py(px(8.))
            .rounded(px(6.))
            .bg(self.field_fill())
            .border_1()
            .border_color(if self.input_focused(K_TEXT) { rgb(t.text_3).into() } else { gpui::transparent_black() })
            // A press anywhere in the box gives the task field the keys.
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.input_focus = Some(K_TEXT.to_owned());
                    cx.notify();
                }),
            )
            // Ctrl+Enter sends from the task; Enter adds a line. Escape closes the dialog.
            .capture_action(cx.listener(|this, a: &gpui::base::input::Enter, _, cx| {
                if a.secondary {
                    this.task_submit(false, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .capture_action(cx.listener(|this, _: &gpui::base::input::Escape, _, cx| {
                this.dialog_cancel();
                cx.stop_propagation();
                cx.notify();
            }))
            .child(self.input_el(K_TEXT, look, t.text, tr("gpui.taskPlaceholder"), window, cx))
            .into_any_element()
    }

    /// The dialog on screen.
    pub(crate) fn task_view(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let d = self.task_dialog.as_ref()?;
        let t = self.tokens;
        let width = 480.;
        let inner = width - 40.;
        let mut body = div().flex_none().flex().flex_col().gap(px(6.)).px(px(20.)).pt(px(16.)).pb(px(16.));
        // What turns Send off now, from the live state, then the last send's error.
        let mut lines: Vec<String> = if d.locked { Vec::new() } else { self.task_fault().map(|f| f.line).into_iter().collect() };
        lines.extend(d.error.clone().filter(|e| !lines.contains(e)));
        let error = (!lines.is_empty()).then(|| {
            div()
                .w_full()
                .flex()
                .flex_col()
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(rgb(t.error_text))
                .children(lines.into_iter().map(|l| div().child(l)))
                .into_any_element()
        });
        let (title, action) = match &d.mode {
            Mode::Send { to } => {
                let (lead, value, hint) = match to {
                    Some(Target::Session(id)) => match self.screens.iter().map(|s| &s.info).find(|s| s.id == *id) {
                        Some(s) if s.coordinator => (Some(self.face(None, 20.)), self.main_name.clone(), tr("gpui.taskSkipperWord").to_owned()),
                        Some(s) => {
                            let place = self.session_place(s).map(|pl| {
                                let p = &self.projects[pl.project];
                                let w = worktrees(p)[pl.worktree];
                                (p.name.clone(), w.branch.clone().unwrap_or_else(|| crate::base_name(&w.path)))
                            });
                            (
                                place.as_ref().and_then(|(p, _)| self.project_mark(p, 16.)),
                                self.card_name(s),
                                place.map(|(p, w)| format!("{p} · {w}")).unwrap_or_default(),
                            )
                        }
                        None => (None, id.chars().take(8).collect(), String::new()),
                    },
                    Some(Target::Skipper(key)) => (Some(self.face(Some(key), 20.)), self.sched_skipper_name(key), tr("gpui.taskSkipperWord").to_owned()),
                    None => (None, tr("gpui.taskChoose").to_owned(), String::new()),
                };
                let empty = to.is_none();
                body = body
                    .child(self.task_label(tr("gpui.taskTo")))
                    .child(self.task_picker(K_TO, TO_STOP, tr("gpui.taskTo"), tr("gpui.taskSearchTargets"), (lead, value, hint, empty), inner, cx))
                    .children(error)
                    .child(div().h(px(6.)))
                    .child(self.task_label(tr("gpui.taskText")))
                    .child(self.task_text_box(window, cx));
                (tr("gpui.taskSendTitle"), if d.pending.is_some() { tr("gpui.taskSendAgain") } else { tr("gpui.taskSend") })
            }
            Mode::New { project, worktree, kind } => {
                let p = self.projects.iter().find(|p| p.name == *project);
                let hint = p.map(|p| if self.remote() { p.path.display().to_string() } else { crate::view::short_path(&p.path) }).unwrap_or_default();
                let wts: Vec<(String, String)> = p
                    .map(|p| worktrees(p).into_iter().map(|w| (w.path.display().to_string(), w.branch.clone().unwrap_or_else(|| crate::base_name(&w.path)))).collect())
                    .unwrap_or_default();
                let shown = wts.iter().find(|(v, _)| *v == worktree.display().to_string()).map(|(_, l)| l.clone()).unwrap_or_default();
                let task = self.ledger.editor.task_types().iter().flatten().find(|x| x.name == *kind);
                let type_lead = task.map(|x| self.agent_glyph(&x.agent, x.command.as_deref(), 14.));
                let type_hint = task.map(|x| match &x.model { Some(m) => format!("{} · {m}", x.agent), None => x.agent.clone() }).unwrap_or_default();
                let type_value = if kind.is_empty() { tr("gpui.taskChooseType").to_owned() } else { kind.clone() };
                let half = (inner - 12.) / 2.;
                body = body
                    .child(self.task_label(tr("gpui.taskProject")))
                    .child(self.task_picker(K_PROJECT, PROJECT_STOP, tr("gpui.taskProject"), tr("gpui.searchProjects"), (self.project_mark(project, 16.), project.clone(), hint, false), inner, cx))
                    .child(div().h(px(6.)))
                    .child(
                        div()
                            .flex()
                            .gap(px(12.))
                            .child(
                                div()
                                    .w(px(half))
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.))
                                    .child(self.task_label(tr("gpui.taskWorktree")))
                                    .child(div().h(px(32.)).rounded(px(6.)).bg(self.field_fill()).border_1().border_color(rgb(t.rule)).child(self.set_picker(
                                        K_WORKTREE,
                                        tr("gpui.taskWorktree"),
                                        &shown,
                                        false,
                                        wts.clone(),
                                        &worktree.display().to_string(),
                                        cx,
                                    ))),
                            )
                            .child(
                                div()
                                    .w(px(half))
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.))
                                    .child(self.task_label(tr("gpui.taskType")))
                                    .child(self.task_picker(K_TYPE, TYPE_STOP, tr("gpui.taskType"), tr("gpui.searchTaskTypes"), (type_lead, type_value, type_hint, kind.is_empty()), half, cx)),
                            ),
                    )
                    .children(error)
                    .child(div().h(px(6.)))
                    .child(self.task_label(tr("gpui.taskTextOptional")))
                    .child(self.task_text_box(window, cx));
                (tr("gpui.taskNewTitle"), tr("gpui.taskStart"))
            }
        };
        Some(self.dialog_of(title.to_owned(), width, vec![body.into_any_element()], Vec::new(), action.to_owned(), d.busy, cx))
    }

    /// The foot's left side: the confirm key, and Replace its task when the
    /// session holds one.
    pub(crate) fn task_extra(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let d = self.task_dialog.as_ref()?;
        let t = self.tokens;
        if d.locked { return None }
        let words = if matches!(d.mode, Mode::Send { .. }) { tr("gpui.taskKeySend") } else { tr("gpui.taskKeyStart") };
        let enter = if cfg!(target_os = "macos") { "⌘+Enter" } else { "Ctrl+Enter" };
        let hint = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(11.))
            .text_color(rgb(t.text_3))
            .child(
                div()
                    .px(px(5.))
                    .h(px(18.))
                    .flex()
                    .items_center()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(t.rule_strong))
                    .font_family("JetBrains Mono")
                    .child(enter),
            )
            .child(words);
        let shown = self.replace_shown();
        let held = shown.as_ref().map_or(0, |s| s.held.len());
        let replace = shown.map(|shown| {
            let pressed = crate::tree::rgba_of(t.text, 0.14);
            let words = if held == 1 { tr("gpui.taskReplace") } else { tr("gpui.taskReplaceAll") };
            crate::prompt::foot_button("task-replace", REPLACE, words, t, cx)
                .flex_none()
                .px(px(12.))
                .disabled(d.busy)
                .bg(t.btn_fill())
                .hover(move |s| s.bg(pressed))
                .text_color(rgb(t.danger))
                // The click replaces what this frame showed, or nothing.
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.task_replace(shown.clone(), cx);
                    cx.notify();
                }))
        });
        // After a lost start: the person starts another session, on purpose.
        // Only while nothing is picked, nothing waits and nothing runs.
        let recovering = matches!(d.mode, Mode::Send { to: None }) && d.pending.is_none() && d.op.is_none() && !d.busy;
        let again = (d.lost_new.is_some() && recovering && replace.is_none()).then(|| {
            let pressed = crate::tree::rgba_of(t.text, 0.14);
            crate::prompt::foot_button("task-start-again", START_AGAIN, tr("gpui.taskStartAnother"), t, cx)
                .flex_none()
                .px(px(12.))
                .disabled(d.busy)
                .bg(t.btn_fill())
                .hover(move |s| s.bg(pressed))
                .text_color(rgb(t.text))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.task_start_again();
                    cx.notify();
                }))
        });
        let replace = replace.or(again);
        // Replace takes the hint's place: the foot has room for one.
        Some(match replace {
            Some(button) => div().flex_1().min_w_0().flex().items_center().child(button).into_any_element(),
            None => hint.into_any_element(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Mode, NewValues, Shown, Target, after_lost, same_selection};

    /// A start the Host lost picks no session: To is empty, and the values
    /// stay for Start another session. A lost send keeps its recipient.
    #[test]
    fn a_lost_start_leaves_to_empty() {
        let new = Mode::New { project: "acme".into(), worktree: "/w".into(), kind: "coding".into() };
        let (mode, kept) = after_lost(&new);
        assert!(matches!(mode, Mode::Send { to: None }));
        assert_eq!(kept, Some(NewValues { project: "acme".into(), worktree: "/w".into(), kind: "coding".into() }));
        let send = Mode::Send { to: Some(Target::Session("p1".into())) };
        let (mode, kept) = after_lost(&send);
        assert!(matches!(mode, Mode::Send { to: Some(Target::Session(id)) } if id == "p1"));
        assert_eq!(kept, None);
    }

    fn shown(target: &str, held: &[&str]) -> Shown {
        Shown { target: target.into(), pending: None, held: held.iter().map(|s| s.to_string()).collect() }
    }

    /// Replace takes the tasks the button showed. A new task in their place,
    /// one more task, another target or no held task refuse the click.
    #[test]
    fn replace_takes_only_the_selection_it_showed() {
        let seen = shown("s:p1", &["a", "b"]);
        assert!(same_selection(&seen, Some(&shown("s:p1", &["b", "a"]))));
        assert!(!same_selection(&seen, Some(&shown("s:p1", &["a", "c"]))));
        assert!(!same_selection(&seen, Some(&shown("s:p1", &["a", "b", "c"]))));
        assert!(!same_selection(&seen, Some(&shown("s:p2", &["a", "b"]))));
        assert!(!same_selection(&seen, None));
    }
}
