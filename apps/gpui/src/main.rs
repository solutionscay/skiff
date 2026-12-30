extern crate gpui_kit as gpui;

mod avatar;
mod changes;
mod clipboard;
mod controls;
mod daemon;
mod drag;
mod face;
mod files;
mod find;
mod fleet;
mod glass;
mod hosts;
mod i18n;
mod icons;
mod input;
mod inputs;
mod keys;
mod launch;
mod ledger;
mod local_host;
#[cfg(target_os = "macos")]
mod macos_update;
mod menubar;
mod mission;
mod native_menu;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod notify;
mod peek;
mod perf;
mod project;
mod prompt;
mod resume;
mod screen;
mod session_theme;
mod settings;
mod side;
mod slider;
mod store;
mod terminal;
mod theme;
mod theme_cards;
mod theme_picker;
mod timeset;
mod tree;
mod tree_selection;
mod ui;
#[cfg(target_os = "linux")]
mod updater;
mod view;
mod window;
mod workspace;

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use daemon::{Command, Connection, Placement, Split, Update};
use gpui::{prelude::*, *};
use screen::{GridSize, Screen};
use skiff_core::{
    group::{Group, SplitDir},
    project::{AgentInfo, Project, Worktree},
    protocol::Event,
    session::{Role, SessionInfo, SessionSpec, SessionState},
};
use theme::{TermColors, Tokens};

/// Where the keys are: on the tree's current row, in the focused pane's
/// terminal, or on an empty pane's tiles. F6 steps between tree and terminal.
#[derive(Clone, PartialEq)]
pub enum Keys {
    Tree,
    Terminal,
    Slot(String),
    /// On the preview over the panes: its tool, or its card.
    Peek,
    /// On the Ledger beside a Skipper's pane: its lit row, or a control of its head.
    Ledger,
    /// On the child grid in a Skipper split.
    Children,
}

pub struct Workspace {
    terminals: terminal::Terminals,
    /// Window state. A temporary Host exchange leaves the last frame in place.
    visible_grids: Vec<(u64, String)>,
    foreground: bool,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    notification_clicks: async_channel::Sender<notify::Target>,
    connection: Connection,
    screens: Vec<Screen>,
    /// The focused session.
    active: Option<String>,
    /// The inventory lost the focused session. Only a new pick can take the keys.
    awaiting_selection: bool,
    /// The group on screen, by id. `None`: the active session alone.
    group: Option<String>,
    /// The current tree row: `project:<name>`, a worktree path, or `session:<id>`.
    current: Option<String>,
    tree_selection: tree_selection::Selection,
    tree_scroll: ScrollHandle,
    projects: Vec<Project>,
    /// The person's own projects not added here yet.
    inventory: Vec<Project>,
    agents: Option<Vec<AgentInfo>>,
    folds: HashSet<String>,
    /// The right-click menu, the last confirm, the palette and the row in rename.
    settings: Option<settings::Settings>,
    ctx: Option<ui::CtxMenu>,
    /// The open menu of File, Edit, View and Help.
    bar: Option<native_menu::Open>,
    /// The system draws no frame for the window: this client draws the title
    /// bar and the edges. It holds which edges are at the screen's side.
    csd: Option<Tiling>,
    /// A press on the title bar: a move of the pointer moves the window.
    title_move: bool,
    /// The window's tooltips.
    tips: controls::Tips,
    /// Where the tiles of each empty pane scrolled to.
    slot_scroll: std::cell::RefCell<HashMap<String, ScrollHandle>>,
    menu_runs: std::collections::HashMap<String, native_menu::Run>,
    latency: menubar::Latency,
    cli_notice: Option<String>,
    menu_sent: String,
    confirm: Option<ui::Confirm>,
    palette: Option<ui::Palette>,
    /// The find bar of the terminal, while it is open.
    find: Option<find::Find>,
    renaming: Option<ui::Renaming>,
    /// The text fields by key, the one with the keys, where each was drawn
    /// last, and the one a press drags a selection in.
    /// The runtime that owns the socket, for a page's own daemon calls.
    rt: tokio::runtime::Handle,
    inputs: HashMap<String, inputs::Slot>,
    input_focus: Option<String>,
    /// Tab moved the keys: the field that takes them selects its text.
    input_tabbed: bool,
    sliders: slider::Sliders,
    /// The field the window's focus was on at the last frame.
    input_real: Option<String>,
    /// Where the keys were before a palette or a rename took them.
    back: (Keys, Option<String>),
    /// The colors the app wears now: the current project's theme, else the app theme.
    tokens: Tokens,
    app_tokens: Tokens,
    app_term: TermColors,
    /// Each project's theme id, and the themes in use by id.
    project_themes: HashMap<String, String>,
    themes: HashMap<String, (Tokens, TermColors, String)>,
    /// The app theme's signature color, for the faces.
    app_signature: String,
    /// Each Skipper's face choice by scope.
    avatars: HashMap<String, (u32, Option<String>)>,
    faces: std::cell::RefCell<HashMap<String, std::sync::Arc<Image>>>,
    /// The finish of every face: plush, gummy or flat.
    avatar_finish: face::Finish,
    focus: FocusHandle,
    face: Font,
    /// The app's terminal text size, in px.
    font_px: f32,
    saving_font: bool,
    zoom_badge: Option<input::ZoomBadge>,
    /// Each session's steps from the app size, by Host.
    pane_fonts: HashMap<String, i8>,
    /// The session shown before this one, for Back.
    previous: Option<String>,
    /// Settings › Appearance: the language, time zone, clock, menu layout as
    /// set and as this window took it, and the glass as set.
    language_set: Option<String>,
    language_saving: bool,
    time_zone: Option<String>,
    clock: Option<String>,
    menu_set: Option<String>,
    menu_now: String,
    glass_set: Option<u8>,
    /// The Glass slider's track on screen, and a drag on it.
    /// The picture under the glass, for the theme it was drawn for.
    ground: glass::Ground,
    /// How many theme overrides "Apply app theme to workspace" cleared.
    themes_cleared: Option<usize>,
    /// The F1 sheet or About Skiff.
    info: Option<menubar::Info>,
    #[cfg(target_os = "linux")]
    updater: updater::Updater,
    /// File › Files…: the library's gallery in a dialog.
    images: Option<settings::FilesDialog>,
    /// The dialog that asks for a branch or for initials, and the color picker.
    prompt: Option<prompt::Prompt>,
    /// The theme dialog of a project, a group or a session.
    theme_pick: Option<theme_picker::Pick>,
    /// Avatar…: the faces and colors of a Skipper.
    avatar: Option<avatar::Pick>,
    color: Option<prompt::ColorPick>,
    /// Where the picker's area and hue bar stand, and the one the pointer drags: 1 or 2.
    color_at: [Option<Bounds<Pixels>>; 2],
    color_drag: u8,
    /// The worktrees git removes now.
    removing: std::collections::HashSet<PathBuf>,
    /// Each worktree's changes as git last gave them, the worktrees a read
    /// runs for, the ones to read again, and the open Changes sections.
    changes: HashMap<PathBuf, skiff_core::git::Changes>,
    changes_asked: std::cell::RefCell<std::collections::HashSet<PathBuf>>,
    changes_stale: std::cell::RefCell<std::collections::HashSet<PathBuf>>,
    changes_open: HashSet<String>,
    /// The sessions of the peek: commands with no row and no pane.
    tools: Vec<Screen>,
    /// The preview of the current row, the count of previews, the row the
    /// preview logic saw last, and the size a new command starts with.
    peek: Option<peek::Peek>,
    peek_gen: u64,
    peek_row: Option<String>,
    peek_grid: (u16, u16),
    /// This run's id on the peek sessions it starts.
    peek_owner: String,
    /// File tools kept running off screen while another row is current, by request.
    parked: HashMap<String, peek::Tool>,
    /// File tools of this client's last run that still run, by request: the
    /// session and the program. Their row shows them again.
    orphans: HashMap<String, (String, String)>,
    /// What `peek_tools` in the store holds, so it is written only on a change.
    peek_saved: std::cell::RefCell<String>,
    /// Apps let go from the peek. Their session goes when they exit.
    released: HashSet<String>,
    /// What each row of the tree previews, as the rows last drew.
    previews: std::cell::RefCell<HashMap<String, peek::Preview>>,
    /// Each folder as last read, the folders a read runs for, the open
    /// Files sections and the open folders.
    listings: HashMap<PathBuf, Result<skiff_core::files::Listing, String>>,
    files_reading: std::cell::RefCell<std::collections::HashSet<PathBuf>>,
    files_open: HashSet<String>,
    folders_open: HashSet<String>,
    /// An empty pane of a group this window just made: the group shows when skiffd lists it.
    pending_group: Option<String>,
    /// Each project's icon file, by project name.
    icons: HashMap<String, PathBuf>,
    /// The fleets that hide their projects, the Skipper this window asked
    /// for, by scope, and the fleet a project added from a fleet's + goes to.
    fleets_hidden: HashSet<String>,
    skipper_wanted: Option<String>,
    add_to_fleet: Option<String>,
    /// The opacity dialog: the project and the percent under the slider.
    /// Then where its track stands, and whether the pointer drags it.
    opacity: Option<(String, u8)>,
    /// The open workspace, the New and Edit dialog, and whether the last
    /// run's workspace was opened again.
    workspace: Option<workspace::Doc>,
    editing: Option<workspace::Editing>,
    workspace_restored: bool,
    /// The failed open message and the recent file it can remove.
    failed_recent: Option<(String, String)>,
    /// A workspace just opened: its saved pick is the project to show.
    workspace_fresh: bool,
    /// The drop under the pointer while a row is in the air, and a drop that
    /// waits for the takeover its confirm asks about.
    tree_drop: Option<drag::TreeDrop>,
    pending_drop: Option<(Vec<String>, drag::TreeDrop)>,
    /// The fleet a drop just made, whose head shows a name field, and the field's fault.
    naming_fleet: Option<(String, Option<String>)>,
    /// What a drop here does, for the name at the pointer.
    drop_label: std::rc::Rc<std::cell::RefCell<String>>,
    /// The project picked when the workspace's file was last read or
    /// written: a pick after it is saved, the one at open is not.
    workspace_pick: Option<String>,
    /// The closed projects, for File › Open closed project.
    closed: Vec<Project>,
    mouse_capture: Option<(u64, String, gpui::MouseButton)>,
    dragging: Option<String>,
    /// A pane divider under the pointer's press: the split's path in the
    /// group's layout ("a" and "b" from the root), and its box on screen.
    divider: Option<(String, Bounds<Pixels>)>,
    marked: String,
    error: Option<String>,
    socket: String,
    mode: launch::Mode,
    /// `S.selectedProject`: the project of the last focused pane or picked
    /// project row. The app wears its theme.
    selected_project: Option<String>,
    /// The project added last, until a session starts: the welcome page names it.
    just_added: Option<String>,
    /// The side panel shows the Skippers list in place of the tree.
    skippers_view: bool,
    /// The agent that Settings names for the Skiff agent.
    agent_pick: Option<String>,
    /// The Skiff agent was asked to start: its pane shows when its session arrives.
    admiral_wanted: bool,
    /// Errors from work off the window's thread.
    errors: async_channel::Sender<(u64, String)>,
    keys: Keys,
    /// The lit tile of the empty pane with the keys.
    slot_lit: usize,
    /// Empty panes whose session is starting, with what starts.
    starting: HashMap<String, String>,
    /// The keyboard is in use: the row with the keys shows its focus lines.
    kbd: bool,
    /// The tree's row keys in the order of the last render, and the rows that fold.
    rows: std::cell::RefCell<Vec<String>>,
    foldable: std::cell::RefCell<HashSet<String>>,
    /// Focus mode hides the tree, the top bar and the status bar.
    focus_mode: bool,
    /// Maximize shows only this pane of the view.
    maximized: Option<String>,
    /// The sessions shown at the last render. Focus mode ends when none stays.
    seen: Vec<String>,
    /// This computer's name, for the top bar.
    host: String,
    /// This run started the daemon.
    started: bool,
    /// The client's and the daemon's memory in MB, for the status bar.
    memory: Option<u64>,
    /// The Skiff agent's name ("Admiral") and the word for a Skipper.
    main_name: String,
    skipper_word: String,
    skippers_order: Vec<String>,
    admiral_seen: Option<(String, std::time::Instant)>,
    /// The Ledger beside a Skipper's pane, and the Skipper split.
    ledger: ledger::Ledger,
    /// Mission control: the crew as a picture over the window.
    mission: mission::Mission,
    /// The known Hosts, the one this window shows, and the link to it.
    hosts: hosts::State,
}

/// Where a session or group lives: a project and one of its worktrees.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub project: usize,
    pub worktree: usize,
}

impl Workspace {
    fn new(
        mut connection: Connection,
        updates: async_channel::Receiver<Update>,
        launch: &launch::Launch,
        rt: tokio::runtime::Handle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let fonts = window.text_system();
        let face = font("JetBrains Mono");
        // This client's own look, from its client.toml.
        let look = skiff_core::config::client::load()
            .map(|c| c.appearance)
            .unwrap_or_default();
        i18n::init(look.language.as_deref());
        timeset::apply(look.time_zone.as_deref(), look.clock.as_deref());
        // The person's own keys, from `[keys]` of client.toml.
        keys::init(
            &skiff_core::config::client::load()
                .map(|c| c.keys)
                .unwrap_or_default(),
        );
        let menu_now = menubar::layout(look.menu_layout.as_deref()).to_owned();
        // A window that is not in front closes its open menu, as a system menu does.
        cx.observe_window_activation(window, |this, window, cx| {
            this.foreground = window.is_window_active();
            if this.foreground {
                // Reclaim the visible grids once, even when their bounds did not change.
                for screen in this.screens.iter_mut().chain(&mut this.tools) {
                    screen.pending_sizes.clear();
                    screen.yielded = None;
                    screen.requested = None;
                }
            } else {
                this.clear_skipper_press();
                this.bar = None;
                for screen in this.screens.iter_mut().chain(&mut this.tools) {
                    screen.follow_size();
                }
            }
            this.sync_terminals(window, cx);
            cx.notify();
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(600))
                    .await;
                let tick = this.update(cx, |view, cx| {
                    if view.latency.tick() || view.pins_changed() {
                        cx.notify();
                    }
                    view.blink(cx);
                });
                if tick.is_err() {
                    break;
                }
            }
        })
        .detach();
        // The open workspace's file: read again when something else changed it.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(2))
                    .await;
                let alive = this.update(cx, |view, cx| {
                    if view.workspace.is_some() {
                        view.check_disk();
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self::listen_host(0, updates, connection.commands.clone(), cx);
        // The status bar's memory reading.
        cx.spawn(async move |this, cx| {
            loop {
                let ok = this.update(cx, |view, cx| {
                    // A remote Host's skiffd is not a process of this computer:
                    // the reading is this app and this computer's skiffd.
                    let now = memory_mb(view.local_daemon_pid());
                    if now != view.memory {
                        view.memory = now;
                        cx.notify();
                    }
                });
                if ok.is_err() {
                    break;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(5))
                    .await;
            }
        })
        .detach();
        hosts::watch(cx);
        let (errors, failed) = async_channel::unbounded::<(u64, String)>();
        cx.spawn(async move |this, cx| {
            while let Ok((route, message)) = failed.recv().await {
                let ok = this.update(cx, |view, cx| {
                    view.with_host(route, |view| {
                        view.admiral_wanted = false;
                        view.error = Some(message);
                    });
                    cx.notify();
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();
        // The theme this client set in its own client.toml, else the person's.
        let app = theme::app_theme(Some(skiff_core::config::client::path()))
            .or_else(|| theme::app_theme(Some(launch.client_toml.clone())));
        // A peek session is no session to the person: it gets no row and no pane.
        let (tools, screens): (Vec<Screen>, Vec<Screen>) = connection
            .sessions
            .drain(..)
            .map(Screen::new)
            .partition(|s| s.info.peek);
        let mut orphans = peek::stored_tools();
        orphans.retain(|_, (session, _)| tools.iter().any(|s| s.info.id == *session));
        let active = screens.first().map(|s| s.info.id.clone());
        Self {
            terminals: Default::default(),
            visible_grids: Vec::new(),
            foreground: window.is_window_active(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            notification_clicks: Self::listen_notifications(window, cx),
            connection,
            tree_selection: Default::default(),
            tree_scroll: Default::default(),
            current: active.as_ref().map(|id| format!("session:{id}")),
            active,
            awaiting_selection: false,
            screens,
            group: None,
            projects: Vec::new(),
            inventory: Vec::new(),
            agents: None,
            folds: HashSet::new(),
            settings: None,
            ctx: None,
            confirm: None,
            palette: None,
            find: None,
            renaming: None,
            rt,
            inputs: HashMap::new(),
            input_focus: None,
            bar: None,
            csd: None,
            title_move: false,
            tips: controls::Tips::new(cx),
            slot_scroll: Default::default(),
            menu_runs: Default::default(),
            latency: Default::default(),
            cli_notice: None,
            menu_sent: String::new(),
            input_tabbed: false,
            sliders: slider::Sliders::new(cx),
            input_real: None,
            back: (Keys::Terminal, None),
            tokens: app.as_ref().map_or(theme::HARBOR, theme::tokens),
            app_tokens: app.as_ref().map_or(theme::HARBOR, theme::tokens),
            app_term: theme::term_colors(app.as_ref().unwrap_or(&theme::default_theme())),
            app_signature: theme::signature(app.as_ref().unwrap_or(&theme::default_theme())),
            avatars: HashMap::new(),
            faces: Default::default(),
            avatar_finish: store::get("skiff.avatarFinish")
                .map_or(face::Finish::DEFAULT, |f| face::Finish::parse(&f)),
            project_themes: HashMap::new(),
            themes: HashMap::new(),
            focus,
            face,
            font_px: look
                .font_size
                .map_or(screen::FONT_SIZE, |size| size.clamp(8, 28) as f32),
            saving_font: false,
            zoom_badge: None,
            pane_fonts: store::get("pane_fonts")
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_default(),
            previous: None,
            language_set: look.language.clone(),
            language_saving: false,
            time_zone: look.time_zone.clone(),
            clock: look.clock.clone(),
            menu_set: look.menu_layout.clone(),
            menu_now,
            glass_set: look.glass,
            ground: glass::Ground::new(app.as_ref()),
            themes_cleared: None,
            info: None,
            #[cfg(target_os = "linux")]
            updater: Default::default(),
            images: None,
            prompt: None,
            theme_pick: None,
            avatar: None,
            color: None,
            color_at: [None, None],
            color_drag: 0,
            removing: Default::default(),
            closed: Vec::new(),
            tree_drop: None,
            pending_drop: None,
            naming_fleet: None,
            drop_label: Default::default(),
            workspace_pick: None,
            workspace: None,
            editing: None,
            workspace_restored: false,
            failed_recent: None,
            workspace_fresh: false,
            fleets_hidden: store::lines("fleets_hidden")
                .unwrap_or_default()
                .into_iter()
                .collect(),
            skipper_wanted: None,
            add_to_fleet: None,
            opacity: None,
            pending_group: None,
            icons: HashMap::new(),
            tools,
            peek: None,
            peek_gen: 0,
            peek_row: None,
            peek_grid: (120, 40),
            peek_owner: peek::owner_id(),
            orphans,
            peek_saved: Default::default(),
            released: HashSet::new(),
            parked: HashMap::new(),
            previews: Default::default(),
            listings: HashMap::new(),
            files_reading: Default::default(),
            files_open: store::lines("files_open")
                .unwrap_or_default()
                .into_iter()
                .collect(),
            folders_open: store::lines("folders_open")
                .unwrap_or_default()
                .into_iter()
                .collect(),
            changes: HashMap::new(),
            changes_asked: Default::default(),
            changes_stale: Default::default(),
            changes_open: store::lines("changes_open")
                .unwrap_or_default()
                .into_iter()
                .collect(),
            mouse_capture: None,
            dragging: None,
            divider: None,
            marked: String::new(),
            error: None,
            socket: launch.socket.display().to_string(),
            mode: launch.mode,
            selected_project: None,
            just_added: None,
            skippers_view: store::get("sidebar_view").as_deref() == Some("skippers"),
            agent_pick: None,
            admiral_wanted: false,
            errors,
            keys: Keys::Terminal,
            slot_lit: 0,
            starting: HashMap::new(),
            kbd: false,
            rows: Default::default(),
            foldable: Default::default(),
            focus_mode: false,
            maximized: None,
            seen: Vec::new(),
            host: host_name(),
            started: launch.started.is_some(),
            memory: None,
            main_name: "Admiral".into(),
            skipper_word: "Skipper".into(),
            skippers_order: Vec::new(),
            admiral_seen: None,
            ledger: ledger::Ledger::new(),
            mission: mission::Mission::new(),
            hosts: hosts::State::new(launch),
        }
    }

    /// The daemon is shared with the desktop app.
    pub fn live(&self) -> bool {
        self.mode == launch::Mode::Live
    }

    /// Keep a theme's colors at hand, by id.
    fn learn_theme(&mut self, id: &str) {
        if !self.themes.contains_key(id)
            && let Some(t) = theme::find(id)
        {
            self.themes.insert(
                id.to_owned(),
                (
                    theme::tokens(&t),
                    theme::term_colors(&t),
                    theme::signature(&t),
                ),
            );
        }
    }

    /// The project the tree marks and the app's colors follow.
    fn current_project(&self) -> Option<usize> {
        let name = self.selected_project.as_deref()?;
        self.projects.iter().position(|p| p.name == name)
    }

    /// `applyApp` of themes.ts: the app wears the current project's theme.
    /// The Skiff agent and a fleet Skipper have no project: alone on screen,
    /// the app takes their session theme, else the app theme.
    fn settle_theme(&mut self) {
        let alone = self.group.is_none().then(|| self.active_index()).flatten();
        let no_project = alone.map(|i| &self.screens[i].info).filter(|s| {
            s.coordinator
                || s.skipper
                    .as_deref()
                    .is_some_and(|k| k.starts_with("fleet:"))
        });
        let id = match no_project {
            Some(s) => s.theme.clone(),
            None => self
                .current_project()
                .and_then(|pi| self.project_themes.get(&self.projects[pi].name).cloned()),
        };
        self.tokens = id
            .as_ref()
            .and_then(|id| self.themes.get(id))
            .map_or(self.app_tokens, |t| t.0);
        // The glass takes the theme the app wears.
        self.ground.wear = id.filter(|id| self.settings.is_none() && self.themes.contains_key(id));
        // Settings is app scope: while it shows, the app wears the app theme.
        if self.settings.is_some() {
            self.tokens = self.app_tokens;
        }
    }

    /// The Skiff agent's session, as skiffd marks it.
    pub fn admiral(&self) -> Option<usize> {
        self.screens
            .iter()
            .position(|s| s.info.coordinator && s.info.state != SessionState::Done)
    }

    /// A project or fleet Skipper's scope: a project name or `fleet:<name>`.
    pub fn skipper_scope(s: &SessionInfo) -> Option<&str> {
        if s.coordinator || s.retiring || s.state == SessionState::Done {
            return None;
        }
        s.skipper.as_deref()
    }

    /// The session has its own row: the Admiral's above the projects, a
    /// Skipper's under its project or fleet head.
    pub fn has_own_row(&self, s: &SessionInfo) -> bool {
        (s.coordinator && s.state != SessionState::Done) || Self::skipper_scope(s).is_some()
    }

    /// The Skipper of a project name or a `fleet:<name>` scope.
    pub fn skipper_of(&self, scope: &str) -> Option<usize> {
        self.screens
            .iter()
            .position(|s| Self::skipper_scope(&s.info) == Some(scope))
    }

    fn find(&self, id: &str) -> Option<usize> {
        self.screens.iter().position(|s| s.info.id == id)
    }

    fn active_index(&self) -> Option<usize> {
        self.active.as_deref().and_then(|id| self.find(id))
    }

    fn shown_group(&self) -> Option<&Group> {
        let id = self.group.as_deref()?;
        self.connection.groups.iter().find(|g| g.id == id)
    }

    fn send(&mut self, command: Command) {
        if self.hosts.down {
            return;
        }
        if self.connection.commands.try_send(command).is_err() {
            self.error = Some(i18n::tr("gpui.disconnected").into());
        }
    }

    fn upsert(&mut self, info: SessionInfo) {
        if info.peek {
            let id = info.id.clone();
            match self.tool_screen(&id) {
                Some(i) => {
                    let s = &mut self.tools[i];
                    s.exited = info.state == SessionState::Done;
                    s.observe_size(info);
                }
                None => {
                    // Left by an app run that is gone: a tool has no screen, so it ends.
                    // skiffd names the owner only while it lives: with no
                    // name, any app may clean up.
                    let stray = info.peek_owner.is_none()
                        && (info.interactive || info.state == SessionState::Done)
                        && !self.orphans.values().any(|(session, _)| *session == id);
                    self.tools.push(Screen::new(info));
                    if stray && !self.remote() && !self.live() {
                        self.send(Command::Kill(vec![id.clone()]));
                    }
                }
            }
            return self.tool_changed(&id);
        }
        if let Some(id) = info.theme.clone() {
            self.learn_theme(&id);
        }
        match self.find(&info.id) {
            Some(i) => {
                if self.screens[i].info.started_at != info.started_at {
                    self.tree_selection.remove(&info.id);
                }
                // A turn that ends can leave new changes: git reads again.
                let ended = self.screens[i].info.state != info.state;
                let s = &mut self.screens[i];
                s.exited = info.state == SessionState::Done;
                s.observe_size(info);
                if ended {
                    self.changes_reload();
                }
            }
            None => self.screens.push(Screen::new(info)),
        }
    }

    fn remove(&mut self, id: &str) {
        if self.tool_screen(id).is_some() {
            return self.tool_removed(id);
        }
        let Some(i) = self.find(id) else { return };
        let picked = self.multi_row(id);
        self.tree_selection.remove(id);
        self.screens.remove(i);
        if self.active.as_deref() == Some(id) {
            // Stay in the group when it still has panes, else the next session.
            let pane = self.shown_group().and_then(|g| {
                g.layout
                    .sessions()
                    .into_iter()
                    .find(|s| self.find(s).is_some())
            });
            // A multi-selection can leave the tree cursor on a different session.
            // Give the surviving pane the keys and keep the other picks.
            if picked
                && self.keys == Keys::Tree
                && !self.peek_on()
                && self
                    .current
                    .as_deref()
                    .is_some_and(|row| row.starts_with("session:"))
                && let Some(next) = &pane
            {
                self.current = Some(format!("session:{next}"));
                self.keys = Keys::Terminal;
            }
            self.active = pane.or_else(|| {
                self.screens
                    .get(i.min(self.screens.len().saturating_sub(1)))
                    .map(|s| s.info.id.clone())
            });
        }
        if self.current.as_deref() == Some(&format!("session:{id}")) {
            self.current = self.active.as_ref().map(|a| format!("session:{a}"));
        }
    }

    fn apply(&mut self, update: Update, cx: &mut Context<Self>) {
        match update {
            Update::ResizeFailed(id, size) => {
                if let Some(s) = self
                    .screens
                    .iter_mut()
                    .chain(&mut self.tools)
                    .find(|s| s.info.id == id)
                    && s.requested == Some(size)
                {
                    s.follow_size();
                    s.retry_resize = true;
                    let route = self.hosts.generation;
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(500))
                            .await;
                        let _ = this.update(cx, |v, cx| {
                            v.with_host(route, |v| {
                                if let Some(s) = v
                                    .screens
                                    .iter_mut()
                                    .chain(&mut v.tools)
                                    .find(|s| s.info.id == id)
                                {
                                    s.retry_resize = false;
                                    cx.notify();
                                }
                            });
                        });
                    })
                    .detach();
                }
            }
            Update::Admiral(source, result) => {
                if self.connection.same_data(&Some(source)) {
                    self.admiral_wanted = false;
                    match result {
                        Ok(id) if self.find(&id).is_some() => self.open_crew(Some(&id)),
                        Ok(_) => self.admiral_wanted = true,
                        Err(error) => self.error = Some(error),
                    }
                }
            }
            Update::Data(data) => {
                self.admiral_wanted = false;
                // A forward that closed keeps the Admiral row: the next one reads it again.
                if data.is_some() {
                    self.connection.admiral_folder = false;
                }
                self.connection.data = data;
                self.connection.projects_loaded = false;
                self.changes.clear();
                self.listings.clear();
                self.files_reading.borrow_mut().clear();
                self.changes_asked.borrow_mut().clear();
            }
            Update::Error(message) => {
                self.starting.clear();
                // A failed edit in Settings shows on its page.
                match &mut self.settings {
                    Some(s) if !self.hosts.background => s.error = Some(message),
                    _ => self.error = Some(message),
                }
            }
            Update::Agents(a) => {
                self.agents = Some(a);
                if !self.hosts.background {
                    self.agents_fields();
                }
            }
            Update::Avatars(a) => {
                self.avatars = a;
                self.faces.borrow_mut().clear();
            }
            Update::Names(main, word, agent, order, folder) => {
                self.connection.admiral_folder = folder;
                self.skippers_order = order;
                self.main_name = main;
                self.skipper_word = word;
                self.agent_pick = agent;
            }
            Update::Projects(mine, theirs, closed) => {
                self.connection.projects_loaded = true;
                self.include_new_projects(&mine);
                self.closed = closed;
                if !self.remote() {
                    self.read_icons(cx);
                }
                self.changes_reload();
                self.project_themes.clear();
                for p in &mine {
                    if let Some(id) = &p.theme {
                        self.learn_theme(id);
                        self.project_themes.insert(p.name.clone(), id.clone());
                    }
                }
                self.projects = mine;
                self.inventory = theirs;
                // The last run's workspace opens again, once the projects are known.
                if !self.remote() && !self.workspace_restored {
                    self.workspace_restored = true;
                    if let Some(path) = store::get("workspace").map(PathBuf::from) {
                        self.load_workspace(&path, true);
                    }
                }
                if self.current_project().is_none() {
                    self.selected_project = self
                        .active_index()
                        .and_then(|i| self.session_place(&self.screens[i].info))
                // `loadProjects`: the focused session's project, else the first one.
                        .map(|pl| self.projects[pl.project].name.clone())
                        .or_else(|| self.projects.first().map(|p| p.name.clone()));
                }
            }
            Update::Peeked(preview, started) => self.peek_started(preview, started),
            Update::Added(path) => {
                // Added from a fleet's +: it goes into that fleet.
                let added = self
                    .projects
                    .iter()
                    .find(|p| skiff_core::project::same_path(&p.path, &path))
                    .map(|p| p.name.clone());
                // In a workspace, it goes in too, so it shows where the person added it.
                if let Some(name) = &added {
                    self.include_added(name);
                }
                if let (Some(name), Some(fleet)) = (added, self.add_to_fleet.take()) {
                    self.project_edit(cx, move || {
                        skiff_core::config::set_project_fleet(&name, &fleet)
                    });
                }
                if let Some(p) = self
                    .projects
                    .iter()
                    .find(|p| skiff_core::project::same_path(&p.path, &path))
                {
                    self.folds.remove(&format!("project:{}", p.name));
                    self.current = Some(format!("project:{}", p.name));
                    // The new project is where we are: its welcome page shows.
                    self.selected_project = Some(p.name.clone());
                    self.just_added = Some(p.name.clone());
                    self.active = None;
                    self.group = None;
                    self.keys = Keys::Tree;
                }
            }
            Update::SelectionFocus(group, id, cursor) => self.selection_focus(group, id, cursor),
            Update::DropFocus(group, id, cursor) => self.drop_focus(group, id, cursor),
            Update::Groups(groups) => {
                self.connection.groups = groups;
                // The group this window made is where we are: it shows, and
                // its first empty pane takes the keys.
                let made = self.pending_group.as_ref().and_then(|slot| {
                    self.connection
                        .groups
                        .iter()
                        .find(|g| g.layout.sessions().contains(slot))
                        .map(|g| (g.id.clone(), slot.clone()))
                });
                if let Some((gid, slot)) = made {
                    self.pending_group = None;
                    self.just_added = None;
                    self.active = None;
                    self.show_group(&gid);
                    self.keys = Keys::Slot(slot);
                }
                if self.group.is_some() && self.shown_group().is_none() {
                    self.group = None;
                }
            }
            Update::Sessions(list) => {
                let ids: HashSet<String> = list.iter().map(|s| s.id.clone()).collect();
                // A missed removal is not a live close. Keep any surviving split
                // on screen, but do not give a neighbor the missing pane's input.
                if self.active.as_ref().is_some_and(|id| !ids.contains(id)) {
                    self.active = None;
                    self.awaiting_selection = true;
                    self.marked.clear();
                    self.dragging = None;
                    self.leave_modes();
                }
                let gone: Vec<String> = self
                    .screens
                    .iter()
                    .chain(&self.tools)
                    .map(|s| s.info.id.clone())
                    .filter(|id| !ids.contains(id))
                    .collect();
                for id in gone {
                    self.remove(&id);
                }
                for s in list {
                    self.upsert(s);
                }
            }
            Update::Open(info, group) => {
                let id = info.id.clone();
                self.just_added = None;
                self.upsert(*info);
                if let Some(g) = group {
                    self.group = Some(g.id.clone());
                    match self.connection.groups.iter_mut().find(|old| old.id == g.id) {
                        Some(old) => *old = g,
                        None => self.connection.groups.push(g),
                    }
                } else {
                    self.group = None;
                }
                self.select(&id);
                self.current = Some(format!("session:{id}"));
                self.starting.clear();
                // The keys stay on the canvas until every pane has a session.
                self.keys = match self.shown_group().and_then(|g| first_slot(&g.layout)) {
                    Some(slot) => {
                        self.slot_lit = 0;
                        Keys::Slot(slot)
                    }
                    None => Keys::Terminal,
                };
            }
            Update::Event(event) => self.event(event, cx),
            Update::Lost => self.host_lost(cx),
        }
    }

    /// The update changes what the window draws. Output of a session with no
    /// pane on screen only fills its grid: the tree and the bars show none of it.
    fn drawn(&self, update: &Update) -> bool {
        let (Update::Event(Event::Output { session, .. })
        | Update::Event(Event::Snapshot { session, .. })) = update
        else {
            return true;
        };
        self.painted(session)
    }

    /// Match the frame even when another Host has a session with the same ID.
    fn painted(&self, id: &str) -> bool {
        !self.hosts.background
            && self
                .visible_grids
                .iter()
                .any(|(route, session)| *route == self.hosts.generation && session == id)
    }

    fn event(&mut self, event: Event, cx: &mut Context<Self>) {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Event::State { session, state, .. } = &event {
            self.wait_moved(session, *state, cx);
        }
        match event {
            Event::SessionCreated { session } if session.peek => return self.upsert(session),
            Event::SessionCreated { session } => {
                // Started elsewhere (the CLI, another client): it joins the tree
                // and leaves the focus where it is.
                let first = self.active.is_none() && !self.awaiting_selection;
                let id = session.id.clone();
                let wanted = self.admiral_wanted && session.coordinator
                    || self.skipper_wanted.is_some()
                        && Self::skipper_scope(&session) == self.skipper_wanted.as_deref();
                if wanted && !session.coordinator {
                    self.skipper_wanted = None;
                }
                self.upsert(session);
                if wanted {
                    // The Skiff agent this window started: its pane shows, and its row keeps the keys.
                    self.admiral_wanted = false;
                    self.show_session(&id);
                    self.keys = Keys::Tree;
                } else if first {
                    self.select(&id);
                }
                return;
            }
            Event::SessionUpdated { session } => {
                // Reaping a killed program can end its status report after SessionRemoved.
                if self.find(&session.id).is_some() || self.tool_screen(&session.id).is_some() {
                    self.upsert(session);
                }
                return;
            }
            Event::SessionRemoved { session } => return self.remove(&session),
            _ => {}
        }
        let id = match &event {
            Event::Snapshot { session, .. }
            | Event::Output { session, .. }
            | Event::Exit { session, .. }
            | Event::Title { session, .. }
            | Event::State { session, .. } => session.clone(),
            _ => return,
        };
        let tool = self.find(&id).is_none();
        let screen = match self.find(&id) {
            Some(i) => &mut self.screens[i],
            None => match self.tools.iter_mut().find(|s| s.info.id == id) {
                Some(s) => s,
                None => return,
            },
        };
        // A command that ended before the subscribe gives its output in the snapshot.
        if let Event::Output { data, .. } | Event::Snapshot { data, .. } = &event {
            perf::add(&perf::BYTES, data.len());
        }
        let fed = matches!(
            event,
            Event::Output { ref data, .. } | Event::Snapshot { ref data, .. } if !data.is_empty()
        );
        match event {
            Event::Snapshot {
                cols, rows, data, ..
            } => screen.feed(&data, Some(GridSize(cols, rows))),
            Event::Output { data, echo, .. } => {
                let received = self.latency.running().then(std::time::Instant::now);
                screen.feed(&data, None);
                if let Some(at) = received.filter(|_| !tool && !data.is_empty()) {
                    self.latency.output(self.hosts.generation, &id, at, echo);
                }
            }
            Event::Title { title, .. } => screen.info.title = title,
            Event::State { state, .. } => {
                screen.info.state = state;
                screen.exited = state == SessionState::Done;
            }
            Event::Exit { code, .. } => {
                screen.exited = true;
                screen.info.state = SessionState::Done;
                screen.info.exit_code = code;
            }
            _ => {}
        }
        let own = id.clone();
        let replies = fed && screen.has_replies();
        // A program can leave synchronized output open. Flush it at the
        // parser deadline even if no more bytes arrive.
        if let Some(deadline) = screen.sync_deadline()
            && screen.timer != Some(deadline)
        {
            screen.timer = Some(deadline);
            let route = self.hosts.generation;
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(deadline.saturating_duration_since(std::time::Instant::now()))
                    .await;
                let _ = this.update(cx, |view, cx| {
                    view.with_host(route, |view| {
                        let screen = match view.find(&id) {
                            Some(i) => view.screens.get_mut(i),
                            None => view.tools.iter_mut().find(|s| s.info.id == id),
                        };
                        if let Some(screen) = screen {
                            if screen.sync_deadline() == Some(deadline) {
                                screen.flush();
                                view.answer_terminal(&id, cx);
                                if view.painted(&id) {
                                    cx.notify();
                                }
                            }
                        }
                    });
                });
            })
            .detach();
        }
        if replies {
            self.answer_terminal(&own, cx);
        }
        // A peek command's output and its end decide what the peek shows.
        if tool {
            if fed {
                self.tool_fed(&own);
            }
            self.tool_changed(&own);
        }
    }

    fn answer_terminal(&mut self, id: &str, cx: &mut Context<Self>) {
        let answer = self.owns_reply(id);
        let Some(screen) = self
            .find(id)
            .map(|i| &self.screens[i])
            .or_else(|| self.tool_screen(id).map(|i| &self.tools[i]))
        else {
            return;
        };
        if answer
            && self.foreground
            && !screen.exited
            && let Some(text) = screen.clipboard_write()
            && self.clipboard_allowed()
        {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        let data = screen.take_replies(self.term_colors(&screen.info), answer);
        if !data.is_empty()
            && let Err(e) = self.connection.client.input_now(
                id,
                data,
                false,
                skiff_core::protocol::InputOrigin::Terminal,
            )
        {
            self.error = Some(e.to_string());
            cx.notify();
        }
    }

    /// Focus a session. In a group, only the focus moves; the layout stays.
    fn select(&mut self, id: &str) {
        let Some(i) = self.find(id) else { return };
        self.marked.clear();
        self.dragging = None;
        if self.active.as_deref() != Some(id) {
            self.previous = self.active.clone();
        }
        self.awaiting_selection = false;
        self.active = Some(id.to_owned());
        if let Some(pl) = self.session_place(&self.screens[i].info) {
            self.selected_project = Some(self.projects[pl.project].name.clone());
        }
        if let Some(gid) = self.group.clone()
            && let Some(g) = self.connection.groups.iter_mut().find(|g| g.id == gid)
        {
            if g.layout.sessions().iter().any(|s| s == id) {
                g.focus = Some(id.to_owned());
            } else {
                self.group = None;
            }
        }
    }

    /// A tree click on a session: its group shows when it has one, else the session alone.
    fn show_session(&mut self, id: &str) {
        self.group = self
            .connection
            .groups
            .iter()
            .find(|g| g.layout.sessions().iter().any(|s| s == id))
            .map(|g| g.id.clone());
        self.select(id);
        self.current = Some(format!("session:{id}"));
    }

    fn show_group(&mut self, gid: &str) {
        let Some(g) = self.connection.groups.iter().find(|g| g.id == gid) else {
            return;
        };
        let ids = g.layout.sessions();
        let target = g
            .focus
            .clone()
            .filter(|f| ids.contains(f) && self.find(f).is_some())
            .or_else(|| ids.into_iter().find(|s| self.find(s).is_some()));
        self.group = Some(gid.to_owned());
        if let Some(t) = target {
            self.select(&t);
        }
        self.current = Some(format!("group:{gid}"));
        self.keys = Keys::Tree;
        // Every pane empty: the keys go to the first pane's tiles.
        let g = self.connection.groups.iter().find(|g| g.id == gid);
        if !self.shown_ids_any()
            && let Some(slot) = g.and_then(|g| first_slot(&g.layout))
        {
            self.slot_lit = 0;
            self.keys = Keys::Slot(slot);
        }
    }

    /// The project and worktree that hold `cwd`: the longest worktree path.
    pub fn place(&self, cwd: &Path) -> Option<Place> {
        let mut best: Option<(usize, Place)> = None;
        for (pi, p) in self.projects.iter().enumerate() {
            for (wi, w) in p.worktrees.iter().enumerate() {
                if cwd.starts_with(&w.path) {
                    let len = w.path.as_os_str().len();
                    if best.is_none_or(|(l, _)| len > l) {
                        best = Some((
                            len,
                            Place {
                                project: pi,
                                worktree: wi,
                            },
                        ));
                    }
                }
            }
        }
        best.map(|(_, p)| p)
    }

    pub fn session_place(&self, s: &SessionInfo) -> Option<Place> {
        self.place(&s.cwd)
    }

    pub fn group_place(&self, g: &Group) -> Option<Place> {
        self.group_place_with(g, || {
            g.layout
                .sessions()
                .iter()
                .filter_map(|id| self.find(id))
                .find_map(|i| self.session_place(&self.screens[i].info))
        })
    }

    fn group_place_with(
        &self,
        g: &Group,
        first_member: impl FnOnce() -> Option<Place>,
    ) -> Option<Place> {
        g.cwd
            .as_deref()
            .and_then(|c| self.place(Path::new(c)))
            .or_else(first_member)
    }

    /// The project color, readable on the surfaces.
    pub fn project_color(&self, p: Option<&Project>) -> u32 {
        let c = p
            .and_then(|p| p.color.as_deref())
            .and_then(theme::hex)
            .unwrap_or(self.tokens.project_default);
        self.tokens.ink(c)
    }

    pub fn term_colors(&self, s: &SessionInfo) -> &TermColors {
        // `themeIdFor`: the session's own theme, else its project's, else the app's.
        s.theme
            .as_ref()
            .or_else(|| {
                let pl = self.session_place(s)?;
                self.project_themes.get(&self.projects[pl.project].name)
            })
            .and_then(|id| self.themes.get(id))
            .map_or(&self.app_term, |t| &t.1)
    }

    /// The folder a new session starts in: the current row's worktree, else
    /// the focused session's.
    fn target_worktree(&self) -> Option<(PathBuf, String, Option<String>)> {
        let from_row = self.current.as_deref().and_then(|key| {
            if let Some(name) = key.strip_prefix("project:") {
                let p = self.projects.iter().find(|p| p.name == name)?;
                let w = worktrees(p).into_iter().next()?;
                return Some((w.path.clone(), start_in(w), Some(p.name.clone())));
            }
            let p = self.projects.iter().find_map(|p| {
                worktrees(p)
                    .into_iter()
                    .find(|w| w.path.as_os_str() == key)
                    .map(|w| (p, w))
            });
            p.map(|(p, w)| (w.path.clone(), start_in(w), Some(p.name.clone())))
        });
        from_row.or_else(|| {
            let s = &self.screens[self.active_index()?].info;
            match self.session_place(s) {
                Some(pl) => {
                    let p = &self.projects[pl.project];
                    let w = worktrees(p)[pl.worktree];
                    Some((w.path.clone(), start_in(w), Some(p.name.clone())))
                }
                None => Some((
                    s.cwd.clone(),
                    i18n::arg("launch.startIn", "name", &base_name(&s.cwd)),
                    None,
                )),
            }
        })
    }

    /// Add project: the projects the daemon knows that this list does not
    /// show, then Choose folder…. With none, the folder dialog opens at once.
    fn add_project_menu(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.local_only(i18n::tr("section.projects")) {
            return;
        }
        if self.inventory.is_empty() {
            return self.choose_folder(cx);
        }
        let mut entries: Vec<ui::Entry> = self
            .inventory
            .iter()
            .map(|p| {
                ui::Entry::Item(ui::Item {
                    icon: None,
                    hint: view::short_path(&p.path),
                    ..ui::item("folder", &p.name, None, ui::Act::AddKnown(p.path.clone()))
                })
            })
            .collect();
        entries.push(ui::Entry::Sep);
        entries.push(ui::Entry::Item(ui::item(
            "folder",
            i18n::tr("remote.chooseFolder"),
            None,
            ui::Act::ChooseFolder,
        )));
        self.open_ctx(i18n::tr("project.add").into(), entries, at, self.project_color(None));
    }

    /// Add a project the daemon knows, from Add project.
    fn add_known(&mut self, path: &std::path::Path) {
        if let Some(p) = self.inventory.iter().find(|p| p.path == path) {
            let (path, from) = (p.path.clone(), Box::new(p.clone()));
            self.send(Command::AddProject(path, Some(from)));
        }
    }

    /// The + menu's entries: Shell, then the enabled agents.
    pub fn launch_choices(&self) -> Vec<Option<&AgentInfo>> {
        let mut out = vec![None];
        out.extend(self.agents.iter().flatten().filter(|a| a.enabled).map(Some));
        out
    }

    /// Start Shell or an agent in `cwd`, as the desktop app's newSession does.
    fn start(&mut self, cwd: PathBuf, agent: Option<AgentInfo>, split: Option<SplitDir>) {
        self.start_in(cwd, agent, split, None)
    }

    fn start_in(
        &mut self,
        cwd: PathBuf,
        agent: Option<AgentInfo>,
        split: Option<SplitDir>,
        slot: Option<(String, String)>,
    ) {
        let place = match slot {
            Some((group, slot)) => Some(Placement::Slot { group, slot }),
            None => split.and_then(|dir| {
                Some(Placement::Split(Split {
                    session: self.active.clone()?,
                    dir,
                    group: self.group.clone(),
                }))
            }),
        };
        self.start_tree_session(cwd, agent, place);
    }

    fn start_tree_session(
        &mut self,
        cwd: PathBuf,
        agent: Option<AgentInfo>,
        place: Option<Placement>,
    ) {
        // A folder of this computer is no folder of a remote Host.
        if !self.folder_of_host(&cwd) && self.local_only(i18n::tr("picker.folders")) {
            return;
        }
        let (cols, rows) = self
            .active_index()
            .map(|i| (self.screens[i].term_size().0, self.screens[i].term_size().1))
            .unwrap_or((120, 40));
        let mut spec: SessionSpec = daemon::shell_spec(Some(cwd), cols, rows);
        if let Some(a) = agent {
            let words: Vec<String> = a.command.split_whitespace().map(str::to_owned).collect();
            let label = callsign(self.screens.iter().map(|s| s.info.label.as_str()));
            spec.role = Role::Agent;
            spec.name = Some(label.clone());
            spec.label = label;
            spec.command = words.first().cloned();
            spec.args = words.into_iter().skip(1).collect();
            if !self.remote() {
                let cfg = skiff_core::config::load().unwrap_or_default();
                skiff_client::cache::add_flags(&cfg, std::slice::from_ref(&a), &mut spec);
            }
        }
        self.send(Command::Create(Box::new(spec), place));
    }

    /// An empty pane's tile: start Shell or the agent there, in the group's folder.
    pub fn fill_slot(&mut self, slot: &str, index: usize) {
        if self.starting.contains_key(slot) {
            return;
        }
        let Some(g) = self
            .connection
            .groups
            .iter()
            .find(|g| g.layout.sessions().iter().any(|s| s == slot))
        else {
            return;
        };
        let Some(choice) = self.launch_choices().get(index).map(|c| c.cloned()) else {
            return;
        };
        // `cwdOf`: the group's own folder, else its first session's.
        let cwd = g.cwd.as_ref().map(PathBuf::from).or_else(|| {
            let ids = g.layout.sessions();
            let i = ids.iter().find_map(|id| self.find(id))?;
            Some(self.screens[i].info.cwd.clone())
        });
        let Some(cwd) = cwd else { return };
        let gid = g.id.clone();
        let name = choice.as_ref().map_or(i18n::tr("welcome.shell").to_owned(), |a| a.id.clone());
        self.starting.insert(slot.to_owned(), name);
        self.start_in(cwd, choice, None, Some((gid, slot.to_owned())));
    }

    /// `removeSlot`: drop an empty pane. One pane left is not a split: the
    /// group goes, and its session shows alone.
    pub fn remove_slot(&mut self, slot: &str) {
        let Some(g) = self
            .connection
            .groups
            .iter()
            .find(|g| g.layout.sessions().iter().any(|s| s == slot))
            .cloned()
        else {
            return;
        };
        let rest = g.layout.without(slot);
        let active = self.group.as_deref() == Some(g.id.as_str());
        match rest {
            Some(layout) if layout.sessions().len() >= 2 => {
                let next = first_slot(&layout);
                let mut g = g;
                g.layout = layout;
                if let Some(old) = self.connection.groups.iter_mut().find(|o| o.id == g.id) {
                    *old = g.clone();
                }
                self.send(Command::SaveGroup(g));
                if active {
                    self.slot_lit = 0;
                    self.keys = next.map_or(Keys::Terminal, Keys::Slot);
                }
            }
            rest => {
                self.connection.groups.retain(|o| o.id != g.id);
                self.send(Command::DeleteGroup(g.id.clone()));
                if !active {
                    return;
                }
                self.group = None;
                let left = rest
                    .map(|l| l.sessions())
                    .unwrap_or_default()
                    .into_iter()
                    .find(|id| self.find(id).is_some());
                match left {
                    Some(id) => {
                        self.show_session(&id);
                        self.keys = Keys::Terminal;
                    }
                    None => {
                        self.current = None;
                        self.keys = Keys::Tree;
                    }
                }
            }
        }
    }

    /// The view on screen has a session.
    fn shown_ids_any(&self) -> bool {
        self.shown_group()
            .is_some_and(|g| g.layout.sessions().iter().any(|id| self.find(id).is_some()))
    }

    fn choose_folder(&mut self, cx: &mut Context<Self>) {
        if self.local_only(i18n::tr("section.projects")) {
            return;
        }
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(i18n::tr("menu.open").into()),
        });
        let route = self.hosts.generation;
        cx.spawn(async move |this, cx| {
            let chosen = paths.await;
            let _ = this.update(cx, |view, cx| {
                if view.hosts.generation != route || view.hosts.down {
                    return;
                }
                match chosen {
                    Ok(Ok(Some(mut p))) if !p.is_empty() => {
                        view.send(Command::AddProject(p.remove(0), None))
                    }
                    Ok(Ok(_)) => {}
                    Ok(Err(e)) => view.error = Some(format!("{}: {e}", i18n::local("Folder picker", "Selector de carpetas", "文件夹选择器"))),
                    Err(_) => view.error = Some(i18n::tr("gpui.pickerClosed").into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The next session that waits, or the next unread one, after the focused one.
    fn next_attention(&mut self, waiting: bool) {
        let rows = self.attention(waiting);
        if rows.is_empty() {
            return;
        }
        let index = rows
            .iter()
            .position(|(r, id)| *r == self.hosts.generation && Some(id) == self.active.as_ref())
            .map_or(0, |i| (i + 1) % rows.len());
        let (route, id) = &rows[index];
        if self.focus_route(*route) {
            self.hosts.folded.remove(&self.hosts.shown);
            self.show_session(id);
        }
    }
}

/// The first empty pane of a layout.
pub fn first_slot(layout: &skiff_core::group::Layout) -> Option<String> {
    layout
        .sessions()
        .into_iter()
        .find(|id| skiff_core::group::is_slot(id))
}

/// This computer's name, as the top bar shows it.
fn host_name() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .or_else(|| {
            let out = std::process::Command::new("hostname").output().ok()?;
            String::from_utf8(out.stdout).ok()
        })
        .map(|s| s.trim().to_owned())
        .unwrap_or_default()
}

/// The resident memory of this client plus skiffd, in MB. Linux only.
fn memory_mb(daemon: Option<i32>) -> Option<u64> {
    let rss = |pid: String| -> Option<u64> {
        let text = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
        let line = text.lines().find(|l| l.starts_with("VmRSS:"))?;
        line.split_whitespace().nth(1)?.parse().ok()
    };
    let app = rss("self".into())?;
    let daemon = daemon.and_then(|p| rss(p.to_string())).unwrap_or(0);
    Some((app + daemon) / 1024)
}

/// A project's worktrees; a plain folder counts as one.
pub fn worktrees(p: &Project) -> Vec<&Worktree> {
    p.worktrees.iter().collect()
}

pub fn base_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.display().to_string())
}

/// The + menu's title: "Start in main".
pub fn start_in(w: &Worktree) -> String {
    let name = w.branch.clone().unwrap_or_else(|| {
        if w.head.is_empty() {
            base_name(&w.path)
        } else {
            "detached".into()
        }
    });
    i18n::arg("launch.startIn", "name", &name)
}

/// A new call sign, as the desktop app picks one, avoiding names in use.
fn callsign<'a>(existing: impl IntoIterator<Item = &'a str>) -> String {
    use std::hash::{BuildHasher, Hasher};
    let ranks = settings::name_list("ranks");
    let nouns = settings::name_list("nouns");
    let pick = |items: &[String]| {
        let n = std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish();
        items[(n % items.len() as u64) as usize].clone()
    };
    let used: HashSet<&str> = existing.into_iter().collect();
    let mut name = format!("{} {}", pick(&ranks), pick(&nouns));
    for _ in 0..12 {
        if !used.contains(name.as_str()) {
            break;
        }
        name = format!("{} {}", pick(&ranks), pick(&nouns));
    }
    name
}

const FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/inter-400.ttf"),
    include_bytes!("../assets/fonts/inter-500.ttf"),
    include_bytes!("../assets/fonts/inter-600.ttf"),
    include_bytes!("../assets/fonts/inter-700.ttf"),
    include_bytes!("../assets/fonts/jetbrains-mono-400.ttf"),
    include_bytes!("../assets/fonts/jetbrains-mono-700.ttf"),
    include_bytes!("../assets/fonts/skiff-wordmark.ttf"),
];

fn main() -> anyhow::Result<()> {
    let launch = match launch::prepare() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("skiff-gpui: {e:#}");
            std::process::exit(1);
        }
    };
    let live = launch.mode == launch::Mode::Live;
    if let Some(pid) = launch.started {
        eprintln!(
            "skiff-gpui: started skiffd {pid} on {}",
            launch.socket.display()
        );
    }
    perf::start();
    let runtime = tokio::runtime::Runtime::new()?;
    let rt = runtime.handle().clone();
    let (connection, updates) = runtime.block_on(daemon::connect(
        launch.socket.clone(),
        launch.inventory.clone(),
        live,
        peek::owner_id(),
    ))?;
    gpui::application()
        .with_assets(icons::Assets)
        .run(move |cx| {
            store::start_sidebar_writer(cx);
            let _ = cx
                .text_system()
                .add_fonts(FONTS.iter().map(|f| Cow::Borrowed(*f)).collect());
            // Closing the window ends this client only. skiffd keeps the sessions.
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            // GPUI Kit's fields, menus and layers need its globals and its root.
            gpui::init(cx);
            #[cfg(target_os = "macos")]
            macos_update::start();
            input::bind_keys(cx);
            gpui::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                        None,
                        size(px(1400.), px(880.)),
                        cx,
                    ))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Skiff".into()),
                        ..Default::default()
                    }),
                    // The system's own title bar and edges where it has them. Where
                    // it has none, `window.rs` draws them.
                    window_decorations: Some(WindowDecorations::Server),
                    window_min_size: Some(size(px(640.), px(400.))),
                    app_id: Some(
                        if live {
                            "skiff-gpui-live"
                        } else {
                            "skiff-gpui"
                        }
                        .into(),
                    ),
                    ..Default::default()
                },
                cx,
                move |window, cx| {
                    cx.new(|cx| Workspace::new(connection, updates, &launch, rt, window, cx))
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
    drop(runtime);
    Ok(())
}
