//! The side panel around the tree: the Tree | Skippers tabs, the Skiff
//! agent's row, the Skipper rows and the Skippers list, as
//! `workspace/skipperRows.ts`, `workspace/skippersView.ts`,
//! `styles/skippers.css` and `styles/tabs.css` draw them.
use crate::i18n;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    Stateful, StatefulInteractiveElement, Styled, Window,
    base::{Button, Tab, Tabs},
    div, phi,
    prelude::FluentBuilder,
    px, rgb, svg,
};
use skiff_core::{
    project::AgentInfo,
    session::{SessionInfo, SessionState, WatchInfo},
};

use crate::{
    Keys, Workspace,
    face::motion::{self, Life},
    icons,
    tree::rgba_of,
};

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

pub(crate) mod folders;
pub(crate) mod groups;
pub(crate) mod skippers;

const WATCH_GRACE: Duration = Duration::from_secs(5);

struct StateWord {
    word: String,
    mark: Option<&'static str>,
    color: u32,
    strong: bool,
    watch_tip: Option<String>,
}

impl StateWord {
    fn plain(word: String, mark: Option<&'static str>, color: u32, strong: bool) -> Self {
        Self {
            word,
            mark,
            color,
            strong,
            watch_tip: None,
        }
    }
}

/// A held line waits for the pane to accept input. Restarting the watcher cannot clear it.
pub(crate) fn watcher_error(w: &WatchInfo) -> bool {
    w.failure.is_some() && held_reason(w).is_none()
}

pub(crate) fn overdue_word(s: &SessionInfo) -> Option<String> {
    let item = s.watch.as_ref()?.overdue.as_ref()?;
    (s.state != SessionState::Done).then(|| i18n::tn("notify.overdue", item.count as usize, &[]))
}

pub(crate) fn held_reason(w: &WatchInfo) -> Option<&str> {
    w.failure.as_ref().filter(|f| f.kind == "held").map(|f| f.message.as_str())
}

/// Host rows already carry their bucket and socket classification. No Host path is local.
pub(super) fn host_task(r: skiff_host_api::HostLedgerRow) -> skiff_client::ledger::Row {
    use skiff_client::ledger::{self, Row};
    Row {
        id: r.id,
        uid: r.uid,
        kind: r.kind,
        parent: r.parent,
        pane_id: r.pane_id,
        pane_gen: r.pane_gen,
        project: r.project,
        task: r.task,
        sent_at: r.sent_at,
        state: r.state,
        reference: r.reference,
        updated_at: r.updated_at,
        task_type: r.task_type,
        reported_at: r.reported_at,
        title: r.title,
        closed_at: r.closed_at,
        gone_at: r.gone_at,
        owner: r.owner,
        flushed_at: r.flushed_at,
        outcome: r.outcome,
        commit_ref: r.commit_ref,
        schedule: r.schedule,
        elsewhere: r.elsewhere,
        bucket: match r.bucket.as_str() {
            ledger::FINISHED => Some(ledger::FINISHED),
            ledger::WORKING => Some(ledger::WORKING),
            _ => Some(ledger::OPEN),
        },
        socket: None,
        result_path: None,
        work_dir: None,
        expects: None,
        live: None,
        interrupted: None,
        agent_on: false,
    }
}

/// Ledger order is oldest first. A nested handoff supplies a title only
/// when its destination has no open top-level work.
pub(super) fn work_titles(rows: &[skiff_client::ledger::Row]) -> HashMap<String, String> {
    let mut titles = HashMap::new();
    let mut fallback = HashMap::new();
    for row in rows.iter().filter(|r| r.state != "done") {
        let handoff = row.kind == "handoff";
        if row.bucket == Some(skiff_client::ledger::FINISHED) || row.parent.is_some() {
            if handoff {
                fallback.insert(row.project.clone(), row);
            }
            continue;
        }
        titles.insert(row.owner.clone(), row);
        if handoff {
            titles.insert(row.project.clone(), row);
        }
    }
    for (scope, row) in fallback {
        titles.entry(scope).or_insert(row);
    }
    titles
        .into_iter()
        .map(|(scope, r)| (scope, Workspace::row_title(r)))
        .collect()
}

/// The row key of the Skiff agent while it has no session.
pub const AGENT_KEY: &str = "skiff-agent";

/// Whose row it is.
#[derive(Clone, Copy, PartialEq)]
pub enum Crew {
    /// The Skiff agent above the projects.
    Admiral,
    /// A fleet's Skipper: a 40px row with a 28px face, under its fleet head.
    Fleet,
    /// A project's Skipper: a 34px row with a 20px face, first under its project.
    Project,
}

const SKIPPER_HEIGHT: f32 = 80.;
const SKIPPER_FACE: f32 = 48.;
const CREW_INSET: f32 = 12.;
const CREW_GAP: f32 = 10.;

impl Workspace {
    /// The agent the Skiff agent starts with: the one Settings names, else the first enabled.
    pub fn admiral_choice(&self) -> Option<&AgentInfo> {
        skiff_client::skipper::choose(self.agents.as_deref()?, self.agent_pick.as_deref())
    }

    /// The line of a Skiff agent with no session: "start claude".
    fn start_line(&self) -> String {
        match self.admiral_choice() {
            Some(a) => i18n::arg("sidebar.agentStart", "agent", &a.id),
            None => i18n::tr("sidebar.noAgentOn").into(),
        }
    }

    /// `#sidebar-view`: Tree | Skippers, half the panel each, as one tab
    /// list. The tab that is on has strong words on one soft rounded fill.
    /// The full height of a tab takes a press.
    pub fn view_tabs(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut waiting = 0usize;
        for id in self.endpoints() {
            if self.hosts.up(id.as_deref())
                && let Some(route) = self.host_route(&id)
            {
                self.with_host(route, |view| {
                    waiting += view.waiting_skippers();
                });
            }
        }
        let t = self.tokens;
        let tab = |id: &'static str, icon: &'static str, word: &'static str, skippers: bool| {
            let on = self.skippers_view == skippers;
            // `--btn-fill-2` for the tab that is on, `--field` under the pointer.
            let fill = rgba_of(t.text, if on { 0.14 } else { 0.06 });
            Tab::new(id)
                .accessibility_label(word)
                .selected(on)
                .group(id)
                .flex_1()
                .min_w_0()
                .h_full()
                .px(px(2.))
                .line_height(phi())
                .cursor_pointer()
                .child(
                    div()
                        .w_full()
                        .h(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(6.))
                        .rounded(px(6.))
                        .text_size(px(13.))
                        .text_color(rgb(if on { t.text } else { t.text_3 }))
                        .when(on, |d| d.bg(fill).font_weight(FontWeight::SEMIBOLD))
                        .when(!on, |d| {
                            d.group_hover(id, |s| s.bg(fill).text_color(rgb(t.text)))
                        })
                        .child(
                            svg()
                                .path(icons::path(icon))
                                .size(px(16.))
                                .flex_none()
                                .text_color(rgb(if on { t.text } else { t.text_3 })),
                        )
                        .child(word)
                        .when(skippers && waiting > 0, |d| {
                            d.child(
                                div()
                                    .font_family("JetBrains Mono")
                                    .text_size(px(11.))
                                    .text_color(rgb(t.waiting_text))
                                    .child(waiting.to_string()),
                            )
                        }),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let click = (this.latency.running() && this.skippers_view != skippers)
                        .then(Instant::now);
                    this.set_skippers_view(skippers);
                    if let Some(click) = click {
                        this.latency.sidebar_saved(skippers, click);
                    }
                    cx.notify();
                }))
        };
        // The side panel is one region with one stop, the current row: the
        // tabs are no stop. Ctrl+Alt+Shift+S switches the views.
        Tabs::new("sidebar-view")
            .tab_stop(false)
            .h(px(40.))
            .flex_none()
            .flex()
            .px(px(10.))
            .child(tab("tab-tree", "tab-tree", i18n::tr("skippers.tabTree"), false))
            .child(tab("tab-skippers", "tab-skippers", i18n::tr("skippers.tabSkippers"), true))
            .into_any_element()
    }

    /// The signature color of the theme a Skipper's pane wears: its
    /// session theme, else its project's, else the app's.
    pub(crate) fn face_theme(&self, scope: Option<&str>) -> &str {
        let session = match scope {
            None => self.admiral(),
            Some(scope) => self.skipper_of(scope),
        }
        .map(|i| &self.screens[i].info);
        let project = match session {
            Some(s) => self
                .session_place(s)
                .map(|pl| self.projects[pl.project].name.as_str()),
            None => scope,
        };
        session
            .and_then(|s| s.theme.as_ref())
            .or_else(|| self.project_themes.get(project?))
            .and_then(|id| self.themes.get(id))
            .map_or(self.app_signature.as_str(), |t| t.2.as_str())
    }

    /// A Skipper's face, `size` px: the generated avatar of its own folder,
    /// else the one its name gives. `scope`: `None` for the Skiff agent, else
    /// the project name or `fleet:<name>`. The picture has a margin for fur
    /// and shadows, so it is drawn twice the face's size around it.
    pub fn face(&self, scope: Option<&str>, size: f32) -> AnyElement {
        self.face_as(scope, size, Life::Awake)
    }

    /// `face` with what the face does: a face in a row with no session or a
    /// done one is `Life::Asleep`, and does not move.
    pub fn face_as(&self, scope: Option<&str>, size: f32, life: Life) -> AnyElement {
        div()
            .size(px(size))
            .flex_none()
            .relative()
            .child(motion::picture(self.face_spec(scope, size, life), size))
            .into_any_element()
    }

    /// What `motion::picture` draws for a Skipper: the avatar of its own
    /// folder in its color, with pictures made for a face `drawn` px wide.
    pub(crate) fn face_spec(&self, scope: Option<&str>, drawn: f32, life: Life) -> motion::Spec {
        let name = scope.unwrap_or("Admiral");
        let choice = self.avatar_choice(scope.unwrap_or_default());
        let stored = choice.as_ref().and_then(|c| c.1.as_deref());
        motion::Spec {
            scope: scope.map(str::to_owned),
            seed: choice.as_ref().map(|c| c.0),
            color: crate::face::avatar_color(name, stored, Some(self.face_theme(scope))),
            // Settings › Appearance › Avatar finish.
            finish: self.avatar_finish,
            drawn,
            life,
        }
    }

    /// The title of a Skipper's work: its terminal title without leading marks.
    fn work_title(s: &SessionInfo) -> String {
        s.title
            .as_deref()
            .unwrap_or_default()
            .trim_start_matches(|c: char| !c.is_alphanumeric())
            .trim_end()
            .to_owned()
    }

    /// Give the watcher time to report after Admiral first appears on this Host.
    pub(super) fn observe_admiral(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.admiral() else {
            self.admiral_seen = None;
            return;
        };
        let s = &self.screens[i].info;
        if self
            .admiral_seen
            .as_ref()
            .is_some_and(|(id, _)| id == &s.id)
        {
            return;
        }
        self.admiral_seen = Some((s.id.clone(), Instant::now()));
        if s.watch.is_none() {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(WATCH_GRACE).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
    }

    // GPUI shares one border color across all edges. Paint the left bar
    // separately so selection never recolors the divider or moves the face.
    fn crew_highlight(
        &self,
        row: Stateful<Div>,
        who: Crew,
        session: Option<&SessionInfo>,
        current: bool,
        waiting: bool,
        on_screen: bool,
        ringed: bool,
    ) -> Stateful<Div> {
        let t = self.tokens;
        let row = row.relative();
        let (row, bar) = if session.is_some_and(|s| self.tree_selection.contains(&s.id)) {
            (row.bg(if current { t.row_sel() } else { rgba_of(t.working, 0.16) }), Some(t.working))
        } else if waiting {
            let fill = if current {
                crate::theme::mix(t.waiting, t.item, 0.68)
            } else {
                t.waiting_bg
            };
            (row.bg(rgb(fill)), Some(t.waiting))
        } else if current {
            (row.bg(t.row_sel()), Some(t.sel_bar))
        } else {
            (row.hover(|st| st.bg(t.hover())), on_screen.then_some(t.sel_bar))
        };
        row.when(who == Crew::Admiral, |d| {
            d.child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(px(1.))
                    .bg(rgb(t.rule)),
            )
        })
        .when(ringed, |d| {
            d.child(
                div()
                    .absolute()
                    .inset_0()
                    .border_t_1()
                    .when(who != Crew::Admiral, |d| d.border_b_1())
                    .when(self.hosts.down, |d| d.border_1())
                    .border_color(rgb(t.text_3)),
            )
        })
        .children(bar.map(|color| {
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(px(2.))
                .bg(rgb(color))
        }))
    }

    /// Admiral or a Skipper in the tree. With no session, the row starts Admiral.
    pub fn crew_row(
        &self,
        who: Crew,
        i: Option<usize>,
        scope: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let s = i.map(|i| &self.screens[i].info);
        let key = match s {
            Some(s) => format!("session:{}", s.id),
            None => AGENT_KEY.to_owned(),
        };
        self.note_row(&key);
        let current = self.current.as_deref() == Some(key.as_str());
        let ringed = self.ringed(&key);
        let on_screen = s.is_some_and(|s| self.on_screen(&s.id));
        let waiting = s.is_some_and(|s| s.state == SessionState::Waiting);
        let (height, face, indent, name_size, title_size) = match who {
            Crew::Admiral => (SKIPPER_HEIGHT, SKIPPER_FACE, CREW_INSET, 16., 13.),
            Crew::Fleet => (40., 28., CREW_INSET, 14., 13.),
            Crew::Project => (34., 20., 22., 13., 12.),
        };
        let name = if who == Crew::Admiral {
            self.main_name.clone()
        } else {
            self.skipper_word.clone()
        };
        let kind = match s {
            Some(s) => icons::agent_kind(s),
            None => self
                .admiral_choice()
                .map_or("other", |a| icons::agent_id_kind(&a.id, &a.command)),
        };
        let title = match s {
            _ if who == Crew::Admiral => self.skipper_work(s, "grand", false),
            Some(s) => overdue_word(s)
                .or_else(|| scope.and_then(|scope| self.ledger_work_title(scope)))
                .unwrap_or_else(|| Self::work_title(s)),
            None => self.start_line(),
        };
        let icon_color = match s.and_then(|s| s.watch.as_ref()) {
            Some(w) if w.overdue.is_some() || watcher_error(w) => t.error,
            Some(_) => t.watch_ink(),
            None if who == Crew::Admiral
                && s.is_some()
                && self
                    .admiral_seen
                    .as_ref()
                    .is_some_and(|(_, seen)| seen.elapsed() >= WATCH_GRACE) =>
            {
                t.error
            }
            None => t.ink(icons::agent_color(kind)),
        };
        // `sidebar.agentOff`, `sidebar.agentLabel` and `sidebar.skipperLabel`.
        let label = match s {
            None => i18n::arg("sidebar.agentOff", "name", &name),
            Some(s) if who == Crew::Admiral => i18n::fill(
                i18n::tr("sidebar.agentLabel"),
                &[
                    ("name", name.as_str()),
                    ("title", title.as_str()),
                    ("state", i18n::state_word(s.state)),
                ],
            ),
            Some(s) => {
                let work = match title.is_empty() {
                    true => i18n::state_word(s.state),
                    false => title.as_str(),
                };
                let scope = scope.unwrap_or_default().trim_start_matches("fleet:");
                i18n::fill(
                    i18n::tr("sidebar.skipperLabel"),
                    &[("scope", scope), ("skipper", name.as_str()), ("title", work)],
                )
            }
        };
        let (label, pencil) = self.row_draft(s, label);
        let row = div()
            .id(SharedString::from(key.clone()))
            .map(|d| self.row_a11y(d, &key, label, None))
            .h(px(height))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(CREW_GAP))
            .pl(px(indent))
            .pr(px(16.))
            .cursor_pointer();
        let row = self.crew_highlight(row, who, s, current, waiting, on_screen, ringed);
        let id = s.map(|s| s.id.clone());
        let menu_id = id.clone();
        // One amber count while Ledger tasks need the person: every row for
        // the Skiff agent, its own rows for a Skipper.
        let needs = s
            .map(|_| self.ledger_needs(if who == Crew::Admiral { None } else { scope }))
            .filter(|n| *n > 0)
            .map(|n| {
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .font_family("JetBrains Mono")
                    .text_size(px(11.))
                    .text_color(rgb(t.waiting))
                    .child(div().size(px(6.)).rounded_full().bg(rgb(t.waiting)))
                    .child(n.to_string())
            });
        let icon = svg()
            .path(icons::path(kind))
            .size(px(14.))
            .flex_none()
            .text_color(rgb(icon_color));
        let name = div()
            .text_size(px(name_size))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(if waiting && !current { t.waiting_text } else { t.text }))
            .child(name);
        let title = div()
            .min_w_0()
            .truncate()
            .text_size(px(title_size))
            .text_color(rgb(if current {
                t.text
            } else if waiting {
                t.waiting_text
            } else {
                t.text_dim
            }))
            .child(title);
        self.selection_cursor(row, current)
            // A face with no session, or with a done one, does not move.
            .child(self.face_as(scope, face, Life::of_session(s.map(|s| s.state))))
            .map(|row| {
                if who == Crew::Admiral {
                    let watch_target = Some((
                        self.hosts.shown.clone(),
                        None,
                        format!("watch-tree:{:?}", self.hosts.shown),
                    ));
                    row.child(self.skipper_text(
                        Self::skipper_heading(name).child(icon),
                        title,
                        self.state_word(s, "grand"),
                        None,
                        watch_target,
                        cx,
                    ))
                } else {
                    row.child(icon).child(name.flex_none()).child(title.flex_1())
                }
            })
            .children(
                scope
                    .map(|owner| self.skipper_sent(owner))
                    .filter(|&n| n > 0)
                    .map(|n| {
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_color(rgb(t.working))
                            .text_size(px(11.))
                            .child(
                                svg()
                                    .path(icons::path("working"))
                                    .size(px(10.))
                                    .text_color(rgb(t.working)),
                            )
                            .child(n.to_string())
                    }),
            )
            .children(needs)
            .children(pencil)
            // Admiral's state line already shows the mark except for exit failures.
            .children(s.filter(|s| {
                who != Crew::Admiral
                    || s.agent_exit.is_some_and(|code| code != 0)
                    || (s.state == SessionState::Done && s.exit_code.is_some_and(|code| code != 0))
            }).and_then(|s| self.state_mark(s)))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                    if let Some(id) = &menu_id {
                        this.row_menu(id, e.position);
                        cx.notify();
                    }
                }),
            )
            .on_click(cx.listener(move |this, e: &gpui::ClickEvent, window, cx| {
                let key = id.as_ref().map_or_else(
                    || AGENT_KEY.to_owned(),
                    |id| format!("session:{id}"),
                );
                if !this.pick_click(key, e.modifiers()) {
                    this.tree_selection = Default::default();
                    this.open_crew(id.as_deref());
                }
                window.focus(&this.focus, cx);
                cx.notify();
            }))
            .into_any_element()
    }

    /// A click on a Skipper's row: its pane shows and the row keeps the
    /// keys. With no session, the Skiff agent starts.
    pub fn open_crew(&mut self, session: Option<&str>) {
        match session {
            Some(id) => {
                self.show_session(id);
                self.keys = Keys::Tree;
            }
            None => {
                self.current = Some(AGENT_KEY.to_owned());
                self.keys = Keys::Tree;
                self.start_admiral();
            }
        }
    }

    /// Starts the Skiff agent. skiffd marks the session, and its row and pane
    /// show when the session arrives.
    pub fn start_admiral(&mut self) {
        if self.admiral_wanted {
            return;
        }
        let route = self.hosts.generation;
        if self.remote() {
            if let Some(c) = self.connection.data.clone().filter(|c| {
                !c.is_closed()
                    && c.hello()
                        .require(&skiff_host_api::Capability::skipper_run())
                        .is_ok()
            }) {
                self.admiral_wanted = true;
                self.send(crate::daemon::Command::Admiral(c));
            } else {
                self.local_only(i18n::tr("settings.tab.skippers"));
            }
            return;
        }
        if self.admiral_choice().is_none() {
            self.error = Some(i18n::tr("gpui.enableAgent").into());
            return;
        }
        // The CLI can bootstrap a daemon and watcher. Live uses only this connection.
        if self.live() {
            self.admiral_wanted = true;
            let client = self.connection.client.clone();
            let errors = self.errors.clone();
            self.rt.spawn(async move {
                use skiff_client::skipper::{Open, open};
                let message = match open(&client, Open::Start).await {
                    Ok(Some(_)) => return,
                    Ok(None) => i18n::tr("gpui.startAgent").to_owned(),
                    Err(e) => format!("{e:#}"),
                };
                let _ = errors.try_send((route, message));
            });
            return;
        }
        let Some(skiff) = std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.join("skiff")))
            .filter(|p| p.is_file())
        else {
            self.error = Some(i18n::tr("gpui.cliMissing").into());
            return;
        };
        self.admiral_wanted = true;
        let errors = self.errors.clone();
        std::thread::spawn(move || {
            let out = std::process::Command::new(skiff)
                .args(["skipper", "--no-attach"])
                .stdin(std::process::Stdio::null())
                .output();
            let failed = match out {
                Ok(o) if o.status.success() => return,
                Ok(o) => String::from_utf8_lossy(&o.stderr).trim().to_owned(),
                Err(e) => e.to_string(),
            };
            let _ = errors.try_send((route, failed));
        });
    }

    /// One live session per scope, even before the Host sends the inventory.
    fn visible_skippers(&self) -> impl Iterator<Item = (usize, &str)> {
        let mut seen = HashSet::new();
        self.screens
            .iter()
            .enumerate()
            .filter_map(move |(i, screen)| {
                let scope = Self::skipper_scope(&screen.info)?;
                if !seen.insert(scope) {
                    return None;
                }
                if let Some(doc) = &self.workspace
                    && !self.hosts.skippers.pinned(&self.hosts.shown, Some(scope))
                    && !scope
                        .strip_prefix("fleet:")
                        .is_some_and(|f| doc.profile.fleets.iter().any(|n| n == f))
                    && !self.projects.iter().any(|p| {
                        let matches = match scope.strip_prefix("fleet:") {
                            Some(f) => p.fleet.as_deref() == Some(f),
                            None => p.name == scope,
                        };
                        matches && self.shows(p)
                    })
                {
                    return None;
                }
                Some((i, scope))
            })
    }

    fn waiting_skippers(&self) -> usize {
        self.admiral()
            .into_iter()
            .chain(self.visible_skippers().map(|(i, _)| i))
            .filter(|&i| self.screens[i].info.state == SessionState::Waiting)
            .count()
    }

    /// Admiral first. Stored scopes precede the remaining scopes in tree order.
    pub fn skipper_rows(&mut self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // A pane fallback must not replace a remembered Skipper before a list step.
        let listed = |key: &str| {
            key.starts_with(groups::ROW)
                || key == AGENT_KEY && self.admiral().is_none()
                || self.skipper_without_session(key).is_some()
                || key.strip_prefix("session:").is_some_and(|id| {
                    self.admiral()
                        .is_some_and(|i| self.screens[i].info.id == id)
                        || self
                            .visible_skippers()
                            .any(|(i, _)| self.screens[i].info.id == id)
                })
        };
        if !self.hosts.background
            && self.last_skipper.is_none()
            && !self.current.as_deref().is_some_and(listed)
            && let Some(key) = self
                .active
                .as_ref()
                .map(|id| format!("session:{id}"))
                .filter(|key| listed(key))
        {
            self.current = Some(key);
        }
        let mut rows = Vec::new();
        let mut list: Vec<(skippers::Pin, usize)> = Vec::new();
        let host = &self.hosts.shown;
        let pins = &self.hosts.skippers;
        if !pins.pinned(host, None)
            && (!self.remote() || self.connection.admiral_folder || self.admiral().is_some())
        {
            list.push(((host.clone(), None), 0));
        }
        let mut number = pins.pins.iter().filter(|p| p.1.is_some()).count();
        for scope in self.skipper_scopes(false) {
            if !pins.pinned(host, Some(&scope)) {
                number += 1;
                list.push(((host.clone(), Some(scope)), number));
            }
        }
        // A group shows its head, then its members. A number stays with its Skipper.
        let blocks = self.skipper_blocks(list.iter().map(|(pin, _)| pin.clone()).collect());
        for (group, members) in blocks {
            let folded = group.as_ref().is_some_and(|g| g.collapsed);
            if let Some(g) = &group {
                rows.push(self.skipper_group_head(g, window, cx));
            }
            if folded {
                continue;
            }
            for pin in members {
                // A member with its own pin keeps the number of its pin.
                let number = list
                    .iter()
                    .find(|(p, _)| *p == pin)
                    .map(|(_, n)| *n)
                    .unwrap_or_else(|| {
                        let mut scoped = pins.pins.iter().filter(|p| p.1.is_some());
                        scoped.position(|p| *p == pin).map_or(0, |i| i + 1)
                    });
                let i = match &pin.1 {
                    Some(scope) => self.skipper_of(scope),
                    None => self.admiral(),
                };
                rows.push(self.skipper_row(pin, i, false, number, cx));
            }
        }
        rows
    }

    /// The state word of a Skippers list row: the most urgent wins.
    fn state_word(&self, s: Option<&SessionInfo>, owner: &str) -> StateWord {
        let t = self.tokens;
        let Some(s) = s else {
            return StateWord::plain(i18n::tr("skippers.wordOff").into(), None, t.text_dim, false);
        };
        let exited = s.state == SessionState::Done || s.agent_exit.is_some();
        if s.state != SessionState::Waiting && let Some(word) = overdue_word(s) {
            return StateWord::plain(word, None, t.error, true);
        }
        let watching = self.watching_status(s, owner);
        match (s.state, watching) {
            (SessionState::Waiting, _) => {
                StateWord::plain(i18n::tr("skippers.wordNeeds").into(), Some("bell"), t.waiting_text, true)
            }
            (SessionState::Working, _) => {
                StateWord::plain(i18n::tr("skippers.wordWorking").into(), Some("working"), t.working, true)
            }
            _ if !exited && s.watch.as_ref().is_some_and(watcher_error) => {
                StateWord::plain(i18n::tr("skippers.wordWatchFailed").into(), None, t.error, true)
            }
            (_, Some((word, tip))) => StateWord {
                word,
                mark: Some("waiting-on"),
                color: t.watch_ink(),
                strong: true,
                watch_tip: Some(tip),
            },
            _ if s.unread => StateWord::plain(i18n::tr("skippers.wordDone").into(), Some("flag"), t.text_2, true),
            _ if !exited => StateWord::plain(i18n::tr("skippers.wordIdle").into(), None, t.text_dim, false),
            _ => StateWord::plain(i18n::tr("skippers.wordExited").into(), Some("shell"), t.text_3, true),
        }
    }

    fn skipper_work(&self, s: Option<&SessionInfo>, owner: &str, pinned: bool) -> String {
        // Admiral owns the grand rows. A program message comes after open work.
        match s {
            Some(s) if s.state == SessionState::Waiting && s.watch.as_ref().is_some_and(|w| w.overdue.is_some()) => {
                overdue_word(s).unwrap_or_default()
            }
            None if pinned => String::new(),
            None => self.start_line(),
            Some(s) => {
                let msg = s
                    .program_status
                    .as_ref()
                    .and_then(|p| p.msg.as_deref())
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .map(str::to_owned);
                let title = Some(Self::work_title(s)).filter(|x| !x.is_empty());
                self.ledger_work_title(owner)
                    .filter(|x| !x.is_empty())
                    .or(msg)
                    .or(title)
                    .unwrap_or_else(|| Self::agent_name(s))
            }
        }
    }

    fn skipper_heading(name: Div) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .min_w_0()
            .child(name.min_w_0().truncate().line_height(px(21.)))
    }

    // Keep the work slot even for an offline pin so names and states stay aligned.
    fn skipper_text(
        &self,
        heading: Div,
        work: Div,
        state: StateWord,
        pencil: Option<Div>,
        watch_target: Option<(Option<String>, Option<String>, String)>,
        cx: &Context<Self>,
    ) -> Div {
        let line = if let (Some(tip), Some((host, scope, btn_id))) = (state.watch_tip, watch_target) {
            let btn = Button::new(SharedString::from(btn_id))
                .focusable(false)
                .accessibility_label(state.word.clone())
                .line_height(phi())
                .flex()
                .items_center()
                .gap(px(4.))
                .h(px(16.))
                .text_size(px(12.))
                .text_color(rgb(state.color))
                .when(state.strong, |d| d.font_weight(FontWeight::MEDIUM))
                .cursor_pointer()
                .hover(|s| s.underline())
                .children(state.mark.map(|m| {
                    svg()
                        .path(icons::path(m))
                        .size(px(12.))
                        .flex_none()
                        .text_color(rgb(state.color))
                }))
                .child(state.word)
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.reveal_watched_tasks(host.clone(), scope.clone(), cx);
                    window.focus(&this.focus, cx);
                    cx.notify();
                }));
            div()
                .flex()
                .items_center()
                .h(px(16.))
                .child(self.tip(btn, tip))
        } else {
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .text_size(px(12.))
                .h(px(16.))
                .line_height(px(16.))
                .text_color(rgb(state.color))
                .when(state.strong, |d| d.font_weight(FontWeight::MEDIUM))
                .children(state.mark.map(|m| {
                    svg()
                        .path(icons::path(m))
                        .size(px(12.))
                        .flex_none()
                        .text_color(rgb(state.color))
                }))
                .child(state.word)
        };
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(1.))
            .child(heading.h(px(21.)))
            .child(work.h(px(18.)).line_height(px(18.)))
            // Use the gap beside the face so the state stays aligned with the title.
            .child(line.relative().children(pencil.map(|p| {
                p.absolute().left(px(-16.)).top(px(2.))
            })))
    }

    fn skipper_row(
        &self,
        pin: skippers::Pin,
        i: Option<usize>,
        pinned: bool,
        number: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let scope = pin.1.as_deref();
        let away = self.host_route(&pin.0).is_none();
        let offline = pinned && self.pin_status(&pin).is_some();
        let who = match scope {
            None => Crew::Admiral,
            Some(s) if s.starts_with("fleet:") => Crew::Fleet,
            _ => Crew::Project,
        };
        let s = i.map(|i| &self.screens[i].info);
        let key = skippers::row_key(&pin, s.map(|s| s.id.as_str()));
        // The shortcut owns the keyboard stop even when its member is visible.
        let duplicate = !pinned && self.hosts.skippers.pins.contains(&pin);
        if !pinned && !duplicate {
            self.note_row(&key);
        }
        let focused = !self.hosts.background && !away && !duplicate;
        let current = focused && self.current.as_deref() == Some(key.as_str());
        let ringed = focused && self.ringed(&key);
        let on_screen = focused && s.is_some_and(|s| self.on_screen(&s.id));
        let waiting = !offline && s.is_some_and(|s| s.state == SessionState::Waiting);
        let name = match (who, scope) {
            (Crew::Admiral, _) if away => "Admiral".into(),
            (Crew::Admiral, _) => self.main_name.clone(),
            (Crew::Fleet, Some(scope)) => scope.trim_start_matches("fleet:").to_owned(),
            (_, scope) => scope.unwrap_or_default().to_owned(),
        };
        let kind = match s {
            Some(s) => icons::agent_kind(s),
            None => self
                .admiral_choice()
                .map_or("other", |a| icons::agent_id_kind(&a.id, &a.command)),
        };
        let latest = self.skipper_work(s, scope.unwrap_or("grand"), pinned);
        let state = match self.pin_status(&pin) {
            Some(status) => StateWord::plain(status.to_owned(), None, t.text_dim, false),
            None => self.state_word(s, scope.unwrap_or("grand")),
        };
        let label = Self::row_label(&name, &latest, &state.word);
        let (label, pencil) = self.row_draft(s, label);
        let face = SKIPPER_FACE;
        let row = div()
            .id(SharedString::from(format!("sk:{pinned}:{pin:?}")))
            .map(|d| {
                if focused {
                    self.row_a11y(d, &key, label, None)
                } else {
                    d.role(gpui::Role::Button).aria_label(label)
                }
            })
            .h(px(SKIPPER_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(CREW_GAP))
            .pl(px(CREW_INSET))
            .pr(px(16.))
            .cursor_pointer();
        let row = self.crew_highlight(row, who, s, current, waiting, on_screen, ringed);
        let picked = self.hosts.skippers.groups.picked(&pin);
        let row = row.when(picked, |d| d.bg(rgba_of(t.working, 0.16)));
        let life = if offline { Life::Asleep } else { Life::of_session(s.map(|s| s.state)) };
        let mut spec = self.face_spec(scope, face, life);
        if away {
            let choice = self.avatar_on(pin.0.as_deref(), scope.unwrap_or_default());
            spec.seed = choice.as_ref().map(|c| c.0);
            spec.color = crate::face::avatar_color(scope.unwrap_or("Admiral"), choice.as_ref().and_then(|c| c.1.as_deref()), None);
        }
        let host = (pinned && !self.hosts.known.is_empty()).then(|| self.host_label(pin.0.as_deref()));
        let row = row.when(offline, |d| d.opacity(0.45));
        let row = self.skipper_gesture(row, &pin, pinned, current, &name, cx);
        let watch_target = (!offline && !away).then(|| {
            (pin.0.clone(), pin.1.clone(), format!("watch-sk:{pinned}:{pin:?}"))
        });
        self.selection_cursor(row, current)
            .child(div().size(px(face)).flex_none().relative().child(motion::picture(spec, face)))
            .when(self.hosts.skippers.numbers && (pinned || focused) && (1..=9).contains(&number) && scope.is_some(), |d| {
                d.child(div().absolute().left(px(CREW_INSET + face - 22.)).bottom(px(14.)).min_w(px(16.)).px(px(3.))
                    .border_1().border_color(rgb(t.rule_strong)).bg(rgb(t.bg_raised))
                    .font_family("JetBrains Mono").text_size(px(11.)).line_height(px(14.)).text_color(rgb(t.text))
                    .child(number.to_string()))
            })
            .child(self.skipper_text(
                Self::skipper_heading(
                    div()
                        .text_size(px(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(t.text))
                        .child(name),
                )
                .when(s.is_some() || !pinned, |d| d.child(
                    svg()
                        .path(icons::path(kind))
                        .size(px(14.))
                        .flex_none()
                        .text_color(rgb(t.ink(icons::agent_color(kind)))),
                ))
                .when(who == Crew::Fleet, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(rgb(t.text_dim))
                            .child(i18n::tr("mission.fleet")),
                    )
                })
                .children(host.map(|label| {
                    div().flex().flex_1().min_w(px(12.)).items_center().justify_end().gap(px(4.))
                        .text_size(px(11.)).text_color(rgb(t.text_dim))
                        .child(svg().path(icons::path(if pin.0.is_some() { "host-remote" } else { "host" })).size(px(12.)).flex_none())
                        .child(div().min_w_0().truncate().child(label))
                })),
                div()
                    .truncate()
                    .text_size(px(13.))
                    .text_color(rgb(if current { t.text_2 } else { t.text_3 }))
                    .child(latest),
                state,
                pencil,
                watch_target,
                cx,
            ))
            .on_click(cx.listener(move |this, e: &gpui::ClickEvent, window, cx| {
                if !this.skipper_pick(&pin, e.modifiers()) {
                    this.open_skipper_row(&pin, cx);
                }
                window.focus(&this.focus, cx);
                cx.notify();
            }))
            .into_any_element()
    }
}
