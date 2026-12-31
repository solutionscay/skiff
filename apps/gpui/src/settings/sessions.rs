//! Settings › Sessions, as `appearance/daemonActivity.ts` draws it: one line
//! for skiffd (version, up time, session count, memory, Sink), then a table
//! with one row for each session. The page reads the list again each 5 s.
use std::{
    cell::RefCell,
    cmp::Ordering,
    collections::HashSet,
    iter::Peekable,
    path::Path,
    rc::Rc,
    str::Chars,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering as AtomicOrdering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, Hsla, InteractiveElement, IntoElement, Modifiers,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, TextRun, Window,
    base::{TableHead, TableRow},
    div, font,
    prelude::FluentBuilder,
    px, rgb,
};
use skiff_core::{
    project::{Project, Worktree},
    protocol::DaemonMetrics,
    session::{Role, SessionInfo, SessionState},
};

use super::{
    Tab,
    kit::{Btn, Col, table},
    stops::{At, Kind},
};
use crate::i18n::{fill, state_word, tn, tr};
use crate::{
    Workspace, base_name,
    daemon::Command,
    theme::mix,
    ui::{Act, Confirm},
};

/// The key of the pick that the Abandon Ship dialog sends: its value is the session ids, one for each line.
const SINK: &str = "set.sessions.sink";

/// The stop of the list's current row, which has the list's keys.
pub const ROWS: &str = "ses-rows";

/// More names than this and the dialog gives the count only.
const NAMES_SHOWN: usize = 5;

/// A column head that sorts.
#[derive(Clone, Copy, Debug, PartialEq)]
enum SortKey {
    State,
    Session,
    Program,
    Workspace,
    Folder,
    Out,
    Age,
}

/// The chosen sort and its direction (`true`: up). It holds while the app runs.
static SORT: Mutex<Option<(SortKey, bool)>> = Mutex::new(None);

/// The number of the last refresh timer. An older timer stops.
static TIMERS: AtomicU64 = AtomicU64::new(0);

/// What the page keeps while Settings is open.
#[derive(Default)]
pub struct State {
    /// The sessions of skiffd, without the peeks.
    list: Vec<SessionInfo>,
    metrics: Option<DaemonMetrics>,
    /// The closed projects, for "closed: name".
    closed: Vec<Project>,
    error: Option<String>,
    /// The number of this page's refresh timer.
    timer: u64,
    /// The selected session ids, and the start of a range.
    sel: HashSet<String>,
    anchor: Option<String>,
    /// The current row: the one stop of the list. With none, the first row.
    cur: Option<String>,
    /// The ids of the rows of the last frame, top to bottom.
    order: RefCell<Rc<Vec<String>>>,
}

impl State {
    /// `pickRow`: a click on a row. Plain: that row alone. `toggle`: add or
    /// drop that row. `range`: the rows from the anchor to that row.
    fn pick(&mut self, order: &[String], id: &str, toggle: bool, range: bool) {
        let Some(b) = order.iter().position(|x| x == id) else {
            return;
        };
        if range {
            let a = self
                .anchor
                .as_ref()
                .and_then(|a| order.iter().position(|x| x == a))
                .unwrap_or(b);
            if !toggle {
                self.sel.clear();
            }
            self.sel.extend(order[a.min(b)..=a.max(b)].iter().cloned());
            if !self.anchor.as_ref().is_some_and(|a| order.contains(a)) {
                self.anchor = Some(id.to_owned());
            }
        } else {
            if !toggle {
                self.sel.clear();
                self.sel.insert(id.to_owned());
            } else if !self.sel.remove(id) {
                self.sel.insert(id.to_owned());
            }
            self.anchor = Some(id.to_owned());
        }
    }
}

impl Workspace {
    /// A key on the list's current row, as the list keys of
    /// `daemonActivity.ts`: Up, Down, Home and End select that row, and
    /// Space selects the current one. True: the list used the key.
    pub fn key_sessions(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(s) = self.settings.as_mut().map(|s| &mut s.sessions) else {
            return false;
        };
        let order = s.order.borrow().clone();
        let at = s
            .cur
            .as_ref()
            .and_then(|c| order.iter().position(|x| x == c))
            .unwrap_or(0);
        let to = match key {
            "down" => at + 1,
            "up" if at == 0 => return true,
            "up" => at - 1,
            "home" => 0,
            "end" => order.len().saturating_sub(1),
            "space" => at,
            _ => return false,
        };
        if let Some(id) = order.get(to) {
            s.pick(&order, id, false, false);
            s.cur = Some(id.clone());
        }
        cx.notify();
        true
    }

    /// A list key with Shift or Ctrl (Cmd on macOS) on the current row, as
    /// `daemonActivity.ts` has them: Shift selects a range from the anchor,
    /// Ctrl moves the current row and keeps the selection, Ctrl+Space turns
    /// one row, and Ctrl+A selects each row. True: the list used the key.
    pub fn mod_sessions(&mut self, key: &str, m: Modifiers, cx: &mut Context<Self>) -> bool {
        let (main, other) = if cfg!(target_os = "macos") {
            (m.platform, m.control)
        } else {
            (m.control, m.platform)
        };
        let Some(s) = self.settings.as_mut() else {
            return false;
        };
        let on_rows = s.tab == Tab::Sessions && s.stops.at() == At::Stop(ROWS.to_owned());
        // Ctrl+Shift with an arrow is the app's list key: Settings steps its pages.
        if !on_rows || m.alt || other || main == m.shift {
            return false;
        }
        let s = &mut s.sessions;
        let order = s.order.borrow().clone();
        if order.is_empty() {
            return false;
        }
        let at = s
            .cur
            .as_ref()
            .and_then(|c| order.iter().position(|x| x == c))
            .unwrap_or(0);
        let to = match key {
            "a" if main => {
                s.sel = order.iter().cloned().collect();
                cx.notify();
                return true;
            }
            "down" => (at + 1).min(order.len() - 1),
            "up" => at.saturating_sub(1),
            "home" => 0,
            "end" => order.len() - 1,
            "space" => at,
            _ => return false,
        };
        let id = order[to].clone();
        if key == "space" {
            s.pick(&order, &id, main, m.shift);
        } else if m.shift {
            s.pick(&order, &id, false, true);
        }
        s.cur = Some(id);
        cx.notify();
        true
    }

    /// Esc on the Sessions page with rows selected: the selection goes, and Settings stays.
    pub fn esc_sessions(&mut self) -> bool {
        let Some(s) = self.settings.as_mut() else {
            return false;
        };
        let used = s.tab == Tab::Sessions && !s.sessions.sel.is_empty();
        if used {
            s.sessions.sel.clear();
        }
        used
    }
}

/// What a refresh reads: the sessions, the metrics, and the first error of a kill.
type Loaded = (
    Result<Vec<SessionInfo>, String>,
    Option<DaemonMetrics>,
    Option<String>,
);

/// One session with the words of its row.
struct Row<'a> {
    s: &'a SessionInfo,
    title: String,
    program: String,
    /// The Workspace cell. `out`: the session is out of the workspace.
    place: String,
    out: bool,
    /// The closed project that holds the session's folder.
    closed: Option<String>,
}

/// A value under a sorted head.
enum Val {
    Num(u64),
    Text(String),
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn bytes(n: u64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1_048_576 {
        format!("{:.1} KB", n as f64 / 1024.)
    } else {
        format!("{:.1} MB", n as f64 / 1_048_576.)
    }
}

/// The last two parts of a long path.
fn folder(path: &Path) -> String {
    let text = path.display().to_string();
    let parts: Vec<&str> = text.split('/').filter(|p| !p.is_empty()).collect();
    if parts.len() > 2 {
        format!("…/{}", parts[parts.len() - 2..].join("/"))
    } else {
        text
    }
}

/// "now", "5m", "3h", "2d". `zero`: under a minute reads "0m", as an up time does.
fn age(at: u64, zero: bool, now: u64) -> String {
    if at == 0 {
        return "—".to_owned();
    }
    let seconds = now.saturating_sub(at) / 1000;
    if seconds < 60 {
        if zero {
            fill(tr("activity.minutes"), &[("n", "0")])
        } else {
            tr("activity.now").to_owned()
        }
    } else if seconds < 3600 {
        fill(
            tr("activity.minutes"),
            &[("n", &(seconds / 60).to_string())],
        )
    } else if seconds < 86400 {
        fill(
            tr("activity.hours"),
            &[("n", &(seconds / 3600).to_string())],
        )
    } else {
        fill(
            tr("activity.days"),
            &[("n", &(seconds / 86400).to_string())],
        )
    }
}

fn state_rank(s: &SessionInfo) -> u64 {
    match s.state {
        SessionState::Waiting => 0,
        SessionState::Working => 1,
        SessionState::Idle => 2,
        SessionState::Done => 3,
    }
}

/// The program in front, else the command line.
fn program(s: &SessionInfo) -> String {
    match s.foreground_program.as_deref().filter(|p| !p.is_empty()) {
        Some(p) => p.to_owned(),
        None => {
            let mut words = vec![s.command.clone()];
            words.extend(s.args.iter().cloned());
            words.join(" ")
        }
    }
}


/// `branchName`: the branch, else "(detached)", else the folder's name.
fn branch_name(w: &Worktree) -> String {
    w.branch.clone().unwrap_or_else(|| {
        if w.head.is_empty() {
            base_name(&w.path)
        } else {
            "(detached)".to_owned()
        }
    })
}

/// `locate`: the project whose longest worktree path holds `cwd`.
fn locate<'a>(projects: &'a [Project], cwd: &Path) -> Option<&'a Project> {
    let mut best: Option<(usize, &Project)> = None;
    for p in projects {
        for w in &p.worktrees {
            let len = w.path.as_os_str().len();
            if cwd.starts_with(&w.path) && best.is_none_or(|(l, _)| len > l) {
                best = Some((len, p));
            }
        }
    }
    best.map(|(_, p)| p)
}

/// The digits at the front of `it`, without the zeros at their front.
fn digits(it: &mut Peekable<Chars<'_>>) -> String {
    let mut n = String::new();
    while let Some(c) = it.peek().copied().filter(|c| c.is_ascii_digit()) {
        if c != '0' || !n.is_empty() {
            n.push(c);
        }
        it.next();
    }
    n
}

/// Text order with no case, and numbers by their value.
fn natural(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(p), Some(q)) if p.is_ascii_digit() && q.is_ascii_digit() => {
                let (m, n) = (digits(&mut x), digits(&mut y));
                let c = m.len().cmp(&n.len()).then_with(|| m.cmp(&n));
                if c != Ordering::Equal {
                    return c;
                }
            }
            (Some(p), Some(q)) => {
                if p != q {
                    return p.cmp(&q);
                }
                x.next();
                y.next();
            }
        }
    }
}

/// Default order: out of the workspace first, then state, then start time.
fn by_default(a: &Row, b: &Row) -> Ordering {
    b.out
        .cmp(&a.out)
        .then(state_rank(a.s).cmp(&state_rank(b.s)))
        .then(a.s.started_at.cmp(&b.s.started_at))
        .then_with(|| a.s.id.cmp(&b.s.id))
}

/// A row's value under a head. `None` is a missing value: it sorts last both ways.
fn sort_value(r: &Row, key: SortKey, now: u64) -> Option<Val> {
    let text = |t: String| (!t.is_empty()).then_some(Val::Text(t));
    match key {
        SortKey::State => Some(Val::Num(state_rank(r.s))),
        SortKey::Session => Some(Val::Text(r.title.clone())),
        SortKey::Program => text(r.program.clone()),
        SortKey::Workspace => Some(Val::Text(r.place.clone())),
        SortKey::Folder => text(r.s.cwd.display().to_string()),
        SortKey::Out => (r.s.output_bytes != 0).then_some(Val::Num(r.s.output_bytes)),
        SortKey::Age => {
            (r.s.started_at != 0).then_some(Val::Num(now.saturating_sub(r.s.started_at)))
        }
    }
}

fn compare(a: &Row, b: &Row, sort: Option<(SortKey, bool)>, now: u64) -> Ordering {
    let Some((key, up)) = sort else {
        return by_default(a, b);
    };
    let c = match (sort_value(a, key, now), sort_value(b, key, now)) {
        (None, None) => return by_default(a, b),
        (None, _) => return Ordering::Greater,
        (_, None) => return Ordering::Less,
        (Some(Val::Num(x)), Some(Val::Num(y))) => x.cmp(&y),
        (Some(Val::Text(x)), Some(Val::Text(y))) => natural(&x, &y),
        (Some(Val::Num(_)), Some(Val::Text(_))) => Ordering::Less,
        (Some(Val::Text(_)), Some(Val::Num(_))) => Ordering::Greater,
    };
    let c = if up { c } else { c.reverse() };
    c.then_with(|| by_default(a, b))
}

/// The width of `text` in the app's font, in px.
fn text_w(window: &Window, text: &str, size: f32, weight: FontWeight) -> f32 {
    if text.is_empty() {
        return 0.;
    }
    let text = text.replace('\n', " ");
    let mut face = font("Inter");
    face.weight = weight;
    let run = TextRun {
        len: text.len(),
        font: face,
        color: Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(text.into(), px(size), &[run], None);
    f32::from(line.width)
}

impl Workspace {
    /// `taskTitle`: the Skiff agent's name, a Skipper's name and scope, else the session's name.
    fn ses_title(&self, s: &SessionInfo) -> String {
        if s.coordinator {
            return self.main_name.clone();
        }
        let pick = |v: &Option<String>| v.as_deref().filter(|x| !x.is_empty()).map(str::to_owned);
        let label = (!s.label.is_empty()).then(|| s.label.clone());
        if let Some(scope) = s.skipper.as_deref() {
            let name = pick(&s.name)
                .or(label)
                .unwrap_or_else(|| "Skipper".to_owned());
            let at = scope.strip_prefix("fleet:").unwrap_or(scope);
            let base = name.strip_prefix(&format!("{at} ")).unwrap_or(&name);
            return format!("{base} · {at}");
        }
        pick(&s.name)
            .or_else(|| {
                if s.role == Role::Agent {
                    label.clone().or(pick(&s.title))
                } else {
                    pick(&s.title).or(label.clone())
                }
            })
            .unwrap_or_else(|| Self::agent_name(s))
    }

    /// The Workspace cell of a session, if it is out of the workspace, and
    /// the closed project that holds its folder.
    fn ses_place(&self, s: &SessionInfo, closed: &[Project]) -> (String, bool, Option<String>) {
        let shut = locate(closed, &s.cwd).map(|p| p.name.clone());
        if let Some(pl) = self.session_place(s) {
            let p = &self.projects[pl.project];
            let w = crate::worktrees(p)[pl.worktree];
            return (format!("{} / {}", p.name, branch_name(w)), false, shut);
        }
        let is = |i: Option<usize>| i.is_some_and(|i| self.screens[i].info.id == s.id);
        if s.coordinator && is(self.admiral()) {
            return (tr("activity.skiffAgent").to_owned(), false, shut);
        }
        if let Some(scope) = s.skipper.as_deref() {
            let fleet = scope.strip_prefix("fleet:");
            let shown = match fleet {
                Some(fleet) => self
                    .projects
                    .iter()
                    .any(|p| p.fleet.as_deref() == Some(fleet)),
                None => self.projects.iter().any(|p| p.name == scope),
            };
            if shown && is(self.skipper_of(scope)) {
                return (fleet.unwrap_or(scope).to_owned(), false, shut);
            }
            if !s.coordinator {
                return (tr("activity.ownerMissing").to_owned(), true, shut);
            }
        }
        match shut {
            Some(name) => (
                fill(tr("activity.closed"), &[("name", &name)]),
                true,
                Some(name),
            ),
            None => (tr("activity.noProject").to_owned(), true, None),
        }
    }

    /// Ends the sessions `kill`, then reads the list and the metrics again.
    fn ses_refresh(&mut self, kill: Vec<String>, cx: &mut Context<Self>) {
        let sunk = !kill.is_empty();
        let pins = self.close_pins(&kill);
        self.bg_client(
            cx,
            move |client| async move {
                let mut failed: Option<String> = None;
                for id in &kill {
                    match client.kill(id).await {
                        Ok(()) => pins.closed(id),
                        Err(e) if failed.is_none() => failed = Some(e.to_string()),
                        Err(_) => {}
                    }
                }
                let list: Result<Vec<SessionInfo>, String> =
                    client.list_sessions().await.map_err(|e| e.to_string());
                // An older skiffd has no metrics request: the table still lists its sessions.
                let metrics = client.daemon_metrics().await.ok();
                let loaded: Loaded = (list, metrics, failed);
                loaded
            },
            move |this, loaded: Loaded, _| {
                let (list, metrics, failed) = loaded;
                let Some(settings) = this.settings.as_mut() else {
                    return;
                };
                let s = &mut settings.sessions;
                if sunk {
                    s.sel.clear();
                }
                match list {
                    Ok(list) => {
                        s.list = list.into_iter().filter(|x| !x.peek).collect();
                        s.metrics = metrics;
                        s.error = None;
                        // Ended sessions leave the selection.
                        let ids: HashSet<&str> = s.list.iter().map(|x| x.id.as_str()).collect();
                        s.sel.retain(|id| ids.contains(id.as_str()));
                        if s.anchor.as_deref().is_some_and(|a| !ids.contains(a)) {
                            s.anchor = None;
                        }
                    }
                    Err(e) => s.error = Some(e),
                }
                if failed.is_some() {
                    s.error = failed;
                }
            },
        );
    }

    /// The shown page reads its data now, then again each 5 s until the page or Settings goes.
    pub fn open_sessions(&mut self, shown: bool, cx: &mut Context<Self>) {
        if !shown {
            return;
        }
        let Some(settings) = self.settings.as_mut() else {
            return;
        };
        let id = TIMERS.fetch_add(1, AtomicOrdering::Relaxed) + 1;
        settings.sessions.timer = id;
        self.ses_refresh(Vec::new(), cx);
        // A remote Host's closed projects came with its projects: this
        // computer's config is not read for them.
        if self.remote() {
            let closed = self.closed.clone();
            if let Some(s) = self.settings.as_mut() {
                s.sessions.closed = closed;
            }
        } else {
            self.ses_read_closed(cx);
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                let on = this.update(cx, |view, cx| {
                    let on = view
                        .settings
                        .as_ref()
                        .is_some_and(|s| s.tab == Tab::Sessions && s.sessions.timer == id);
                    if on {
                        view.ses_refresh(Vec::new(), cx);
                    }
                    on
                });
                if !matches!(on, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// This computer's closed projects, from its config.
    fn ses_read_closed(&mut self, cx: &mut Context<Self>) {
        self.bg(
            cx,
            || {
                skiff_core::project::list()
                    .map(|all| {
                        all.into_iter()
                            .filter(|p| p.closed)
                            .collect::<Vec<Project>>()
                    })
                    .unwrap_or_default()
            },
            |this, closed: Vec<Project>, _| {
                if let Some(s) = this.settings.as_mut() {
                    s.sessions.closed = closed;
                }
            },
        );
    }

    /// The page has no field.
    pub fn commit_sessions(&mut self, _key: &str, _text: &str, _cx: &mut Context<Self>) {}

    /// The Abandon Ship dialog said yes: the sessions of `value` end.
    pub fn pick_sessions(&mut self, key: &str, value: &str, cx: &mut Context<Self>) {
        if key != SINK {
            return;
        }
        let ids: Vec<String> = value
            .lines()
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect();
        if !ids.is_empty() {
            self.ses_refresh(ids, cx);
        }
    }

    /// The sessions the app holds, without the peeks.
    pub fn count_sessions(&self) -> String {
        self.screens
            .iter()
            .filter(|s| !s.info.peek)
            .count()
            .to_string()
    }

    /// Sink: asks with the Abandon Ship dialog. `picked`: each selected session's id and name.
    fn ses_ask_sink(&mut self, picked: &[(String, String)]) {
        if picked.is_empty() {
            return;
        }
        let n = picked.len();
        let names: Vec<&str> = picked.iter().map(|p| p.1.as_str()).collect();
        let (body, action) = if n == 1 {
            (
                fill(tr("sink.bodyOne"), &[("name", names[0])]),
                tr("sink.actionOne").to_owned(),
            )
        } else {
            let list = if n <= NAMES_SHOWN {
                fill(
                    tr("sink.listNames"),
                    &[("n", &n.to_string()), ("names", &names.join("\n"))],
                )
            } else {
                fill(tr("sink.listCount"), &[("n", &n.to_string())])
            };
            (
                format!("{list}\n{}", tr("sink.lost")),
                tn("sink.action", n, &[]),
            )
        };
        let ids: Vec<&str> = picked.iter().map(|p| p.0.as_str()).collect();
        self.confirm = Some(Confirm {
            title: tr("sink.title").to_owned(),
            body,
            action,
            act: Act::Pick(SINK.to_owned(), ids.join("\n")),
        });
    }

    /// Reveal: Settings closes and the session's pane shows. A closed project opens again.
    fn ses_reveal(
        &mut self,
        id: &str,
        closed: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_settings(window, cx);
        self.run(Act::Show(id.to_owned()), window, cx);
        // A remote Host's closed project opens on that Host, from the
        // revision its projects have now. This computer's config stays.
        if self.remote() {
            let Some(name) = closed else { return };
            let Some(c) = self.host_can(skiff_host_api::Capability::project_config()) else {
                return;
            };
            let project = name.clone();
            return self.bg_host(
                cx,
                c,
                move |c| async move {
                    use skiff_client::host::data;
                    let (_, revision) = data::project_rows(&c).await.map_err(data::message)?;
                    let Some(revision) = revision else {
                        return Ok(false);
                    };
                    data::project_edit(
                        &c,
                        &revision,
                        &project,
                        skiff_host_api::ProjectEdit::Closed { closed: false },
                    )
                    .await
                    .map(|_| true)
                    .map_err(data::message)
                },
                move |this, done: Result<bool, String>, _| match done {
                    Ok(true) => {
                        this.selected_project = Some(name);
                        this.send(Command::Projects);
                    }
                    Ok(false) => {}
                    Err(e) => this.error = Some(e),
                },
            );
        }
        if let Some(name) = closed {
            let project = name.clone();
            self.bg(
                cx,
                move || {
                    skiff_core::config::set_project_closed(&project, false)
                        .map_err(|e| e.to_string())
                },
                move |this, done: Result<(), String>, _| match done {
                    Ok(()) => {
                        this.selected_project = Some(name);
                        this.send(Command::Projects);
                    }
                    Err(e) => this.error = Some(e),
                },
            );
        }
    }

    /// The page: its head, the skiffd line, the column heads, then one row for each session.
    pub fn page_sessions(&self, window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = self.tokens;
        let mut page = vec![self.set_head(tr("settings.tab.activity"), Vec::new(), cx)];
        let Some(state) = self.settings.as_ref().map(|s| &s.sessions) else {
            return page;
        };
        let sort = SORT.lock().ok().and_then(|s| *s);
        let now = now_ms();
        let mut rows: Vec<Row> = state
            .list
            .iter()
            .map(|s| {
                let (place, out, closed) = self.ses_place(s, &state.closed);
                Row {
                    s,
                    title: self.ses_title(s),
                    program: program(s),
                    place,
                    out,
                    closed,
                }
            })
            .collect();
        rows.sort_by(|a, b| compare(a, b, sort, now));
        let order: Rc<Vec<String>> = Rc::new(rows.iter().map(|r| r.s.id.clone()).collect());
        *state.order.borrow_mut() = order.clone();
        let cur = state
            .cur
            .clone()
            .filter(|c| order.contains(c))
            .or_else(|| order.first().cloned());
        let picked: Vec<(String, String)> = rows
            .iter()
            .filter(|r| state.sel.contains(&r.s.id))
            .map(|r| (r.s.id.clone(), r.title.clone()))
            .collect();
        let n = picked.len();

        // The skiffd line. A value the daemon did not report shows a dash.
        let m = state.metrics.as_ref();
        let version = m
            .map(|m| m.version.clone())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| self.connection.version.clone());
        let up = m
            .filter(|m| m.started_at != 0)
            .map_or("—".to_owned(), |m| age(m.started_at, true, now));
        let memory = m
            .filter(|m| m.memory_bytes != 0)
            .map_or("—".to_owned(), |m| bytes(m.memory_bytes));
        let count = state.list.len();
        let span = |text: String| div().flex_none().ml(px(24.)).child(text);
        let word = if n > 1 {
            tr("sink.selected")
        } else {
            tr("sink.one")
        };
        // Sink kills the selected sessions. It asks first.
        let sink = self
            .set_btn(
                "ses-sink",
                word,
                Btn::Danger,
                (n > 0).then(|| {
                    Self::press(cx, move |this, _, _, cx| {
                        this.ses_ask_sink(&picked);
                        cx.notify();
                    })
                }),
                cx,
            )
            .ml(px(12.))
            .into_any_element();
        page.push(
            div()
                .h(px(40.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(12.))
                .bg(rgb(t.head))
                .border_b_1()
                .border_color(rgb(t.rule))
                .child(div().flex_none().child(if version.is_empty() {
                    "skiffd".to_owned()
                } else {
                    format!("skiffd {version}")
                }))
                .child(span(fill(tr("activity.up"), &[("time", &up)])))
                .child(span(tn("palette.sessions", count, &[])))
                .child(span(fill(tr("activity.memory"), &[("size", &memory)])))
                .child(div().flex_1())
                .child(div().flex_none().text_color(rgb(t.text_3)).child(if n > 0 {
                    fill(tr("sink.picked"), &[("n", &n.to_string())])
                } else {
                    String::new()
                }))
                .child(sink)
                .into_any_element(),
        );

        // The first three columns are as wide as their widest text, up to a limit.
        let plain = FontWeight::default();
        let head_w = |label: &str, key: SortKey| {
            let arrow = if sort.is_some_and(|s| s.0 == key) {
                4. + text_w(window, "↑", 11., FontWeight::MEDIUM)
            } else {
                0.
            };
            text_w(window, label, 12., FontWeight::MEDIUM) + arrow
        };
        let fit = |head: f32, cells: f32, cap: f32| (head.max(cells) + 26.).ceil().min(cap);
        let state_w = rows
            .iter()
            .map(|r| 16. + text_w(window, state_word(r.s.state), 12., plain))
            .fold(0., f32::max);
        let name_w = rows
            .iter()
            .map(|r| text_w(window, &r.title, 13., plain))
            .fold(0., f32::max);
        let program_w = rows
            .iter()
            .map(|r| text_w(window, &r.program, 12., plain))
            .fold(0., f32::max);
        let cols = [
            Col::W(fit(
                head_w(tr("activity.colState"), SortKey::State),
                state_w,
                120.,
            )),
            Col::W(fit(
                head_w(tr("activity.colSession"), SortKey::Session),
                name_w,
                300.,
            )),
            Col::W(fit(
                head_w(tr("activity.colProgram"), SortKey::Program),
                program_w,
                140.,
            )),
            Col::Grow,
            Col::Grow,
            Col::W(80.),
            Col::W(52.),
            Col::W(88.),
        ];

        // A head that sorts: a click sorts by it, and again reverses.
        let heads: [(&'static str, Option<SortKey>, bool); 8] = [
            (tr("activity.colState"), Some(SortKey::State), false),
            (tr("activity.colSession"), Some(SortKey::Session), false),
            (tr("activity.colProgram"), Some(SortKey::Program), false),
            (tr("activity.colWorkspace"), Some(SortKey::Workspace), false),
            (tr("activity.colFolder"), Some(SortKey::Folder), false),
            (tr("activity.colOut"), Some(SortKey::Out), true),
            (tr("activity.colAge"), Some(SortKey::Age), true),
            (tr("activity.colActions"), None, false),
        ];
        let head_cells: Vec<AnyElement> = heads
            .into_iter()
            .map(|(label, key, num)| {
                let Some(key) = key else {
                    return div().px(px(12.)).truncate().child(label).into_any_element();
                };
                let on = sort.filter(|s| s.0 == key);
                // `.set-sort`: a column head that sorts.
                let run = Self::press(cx, move |_, _, _, cx| {
                    if let Ok(mut sort) = SORT.lock() {
                        let up = match *sort {
                            Some((k, up)) if k == key => !up,
                            _ => true,
                        };
                        *sort = Some((key, up));
                    }
                    cx.notify();
                });
                self.stop_btn(format!("ses-sort:{key:?}"), Some(run), (0., 0.), cx)
                    .size_full()
                    .justify_start()
                    .gap(px(4.))
                    .px(px(12.))
                    .when(num, |d| d.justify_end())
                    .when(on.is_some(), |d| d.text_color(rgb(t.text)))
                    .hover(|s| s.text_color(rgb(t.text)))
                    .child(div().min_w_0().truncate().child(label))
                    .when_some(on, |d, (_, up)| {
                        d.child(div().flex_none().text_size(px(11.)).child(if up {
                            "↑"
                        } else {
                            "↓"
                        }))
                    })
                    .into_any_element()
            })
            .collect();
        let header = TableRow::new("sessions-head", 1).child(
            self.set_row(
                &cols,
                head_cells
                    .into_iter()
                    .enumerate()
                    .map(|(i, cell)| {
                        TableHead::new(("heading", i), i + 1)
                            .size_full()
                            .flex()
                            .items_center()
                            .child(cell)
                            .into_any_element()
                    })
                    .collect(),
            )
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(t.text_3)),
        );
        let mut body = Vec::with_capacity(rows.len());

        let cell = |text: String, bad: bool| {
            div()
                .px(px(12.))
                .truncate()
                .text_size(px(12.))
                .text_color(rgb(if bad { t.error_text } else { t.text_2 }))
                .child(text)
                .into_any_element()
        };
        let num = |text: String| {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_end()
                .px(px(12.))
                .text_size(px(12.))
                .text_color(rgb(t.text_2))
                .child(text)
                .into_any_element()
        };
        for (index, r) in rows.iter().enumerate() {
            let id = r.s.id.clone();
            let sel = state.sel.contains(&id);
            // The side panel's state mark, in its state color.
            let dot = match r.s.state {
                SessionState::Working => t.working,
                SessionState::Waiting => t.waiting,
                SessionState::Idle => t.text_dim,
                SessionState::Done => t.done,
            };
            let state_cell = div()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .text_size(px(12.))
                .text_color(rgb(t.text_2))
                .child(div().size(px(8.)).flex_none().bg(rgb(dot)))
                .child(state_word(r.s.state))
                .into_any_element();
            let name = div()
                .px(px(12.))
                .truncate()
                .child(r.title.clone())
                .into_any_element();
            // A Skipper with no owner in the workspace has no pane to show.
            // So does a session this window does not hold.
            let can =
                self.find(&id).is_some() && !(r.s.skipper.is_some() && !r.s.coordinator && r.out);
            let (reveal_id, shut) = (id.clone(), r.closed.clone());
            let reveal = self
                .quiet_btn(
                    format!("ses-reveal:{id}"),
                    div().child(tr("activity.reveal")).into_any_element(),
                    can.then(|| {
                        Self::press(cx, move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.ses_reveal(&reveal_id, shut.clone(), window, cx);
                            cx.notify();
                        })
                    }),
                    false,
                    cx,
                )
                .size_full()
                .into_any_element();
            let cells = vec![
                state_cell,
                name,
                cell(r.program.clone(), false),
                cell(r.place.clone(), r.out),
                cell(folder(&r.s.cwd), false),
                num(if r.s.output_bytes != 0 {
                    bytes(r.s.output_bytes)
                } else {
                    "—".to_owned()
                }),
                num(age(r.s.started_at, false, now)),
                reveal,
            ];
            // Click selects. Shift+click adds the range, Ctrl+click (⌘ on macOS) adds or drops the row.
            let (pick_id, pick_order) = (id.clone(), order.clone());
            // The current row is the list's one stop: it has the list's keys.
            // Its focus is before the row's Reveal in the Tab order, and its
            // ring is over the row.
            let (mark, focus) = match cur.as_ref() == Some(&id) {
                true => {
                    let (mark, handle) = self.stop_made(ROWS, Kind::Press, 0., 0., cx);
                    (Some(mark), handle)
                }
                false => (None, None),
            };
            body.push(
                div()
                    .id(SharedString::from(format!("ses-row:{id}")))
                    .flex_none()
                    .child(
                        self.data_row(index + 2, &cols, cells)
                            .relative()
                            .aria_label(r.title.clone())
                            .aria_selected(sel)
                            .when_some(focus, |row, h| {
                                // The list handles Space. Don't synthesize a second
                                // click on key-up or interfere with Reveal.
                                row.track_focus(&h.clone().tab_stop(true)).capture_key_down(
                                    move |e, window, _| {
                                        if h.is_focused(window)
                                            && matches!(e.keystroke.key.as_str(), "space" | "enter")
                                        {
                                            window.prevent_default();
                                        }
                                    },
                                )
                            })
                            .when(sel, |d| d.bg(t.row_sel()))
                            .when(!sel, |d| d.hover(|s| s.bg(rgb(mix(t.bg, t.text, 0.06)))))
                            // A selected row has the selection bar. A row out of the workspace has a red bar.
                            .when(sel || r.out, |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .left_0()
                                        .top_0()
                                        .bottom_0()
                                        .w(px(2.))
                                        .bg(rgb(if r.out { t.error } else { t.sel_bar })),
                                )
                            })
                            .children(mark)
                            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                                this.stop_take(ROWS);
                                if let Some(s) = this.settings.as_mut() {
                                    let m = e.modifiers();
                                    s.sessions.pick(
                                        &pick_order,
                                        &pick_id,
                                        m.secondary(cx),
                                        m.shift,
                                    );
                                    s.sessions.cur = Some(pick_id.clone());
                                }
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
        }
        page.push(
            table::table("sessions-table", cols.len(), header, rows.len())
                .accessibility_label(tr("settings.tab.activity"))
                .a11y_synthetic_children(|tree| tree.parent_node().set_multiselectable())
                .child(table::body(body))
                .into_any_element(),
        );
        if rows.is_empty() {
            page.push(
                self.set_row(
                    &[Col::Grow],
                    vec![cell(tr("activity.none").to_owned(), false)],
                )
                .into_any_element(),
            );
        }
        if let Some(e) = &state.error {
            page.push(self.set_error(e));
        }
        page
    }
}
