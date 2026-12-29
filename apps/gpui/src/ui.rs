//! What opens over the window: the context menu, the confirm dialog, the
//! command palette and the inline rename, as `ui/menu.ts`, `ui/confirm.ts`,
//! `ui/switcher.ts` and `workspace/rename.ts` do them. Each entry carries an
//! [`Act`]; a key, a menu item and a palette entry run the same one.
//!
//! This file has the actions and the menus of a session, a pane and a group.
//! `menu` draws a menu and its flyouts and reads their keys and the pointer,
//! `confirm` is the dialog that asks first, and `palette` has the command
//! list and the palette.
use std::path::PathBuf;

use gpui::{
    Context, Div, InteractiveElement, ParentElement, Pixels, Point, ScrollHandle, Stateful,
    StatefulInteractiveElement, Styled, Window, div, point, px, rgb, svg,
};
use skiff_core::{
    group::{Group, SplitDir},
    project::AgentInfo,
    session::{Role, SessionInfo, SessionState},
};

use crate::{Keys, Workspace, daemon::Command, icons, tree::rgba_of};

mod confirm;
mod menu;
mod palette;

/// One thing the app does, with its target.
#[derive(Clone, PartialEq)]
pub enum Act {
    /// An action of the keymap, by its key after Ctrl+Shift: "t", "enter", "up".
    Key(&'static str),
    Rename(String),
    RenameGroup(String),
    RemoveFromGroup(String),
    ClosePane(String),
    /// End session…: asks first.
    AskEnd(String),
    End(String),
    Ungroup(String),
    /// Kill all sessions…: asks first while one runs.
    AskKillGroup(String),
    KillGroup(Vec<String>),
    /// The second step of Add pane: the list of what to start.
    SplitMenu(String, SplitDir),
    /// Show a session as the child of the Skipper split on screen.
    Child(String),
    /// Start the chosen program beside the session.
    SplitStart(String, SplitDir, Option<Box<AgentInfo>>),
    /// Start the launch choice in the group: its first empty pane, else a new pane on the right.
    GroupStart(String, Option<Box<AgentInfo>>),
    Maximize(String),
    FocusMode(String),
    Show(String),
    Worktree(String, PathBuf),
    Settings,
    /// The F1 sheet, and About Skiff.
    Shortcuts,
    About,
    /// A menu of the menu bar, by its name.
    BarMenu(&'static str),
    /// A pick in a Settings picker: its key and the picked value.
    Pick(String, String),
    /// A page of Settings.
    SettingsTab(crate::settings::Tab),
    Admiral,
    SidebarView,
    Quit,
    /// The menu of a project's row, and of a worktree's row.
    ProjectMenu(String),
    WorktreeMenu(String, PathBuf),
    /// A flyout of the project menu: "session" or "appearance".
    ProjectSub(String, &'static str),
    /// The start choices at a worktree, and one of them started there.
    StartMenu(String, PathBuf),
    StartAt(PathBuf, Option<Box<AgentInfo>>),
    NewWorktree(String),
    Reveal(PathBuf),
    CopyPath(PathBuf),
    ProjectColor(String),
    ProjectTheme(String),
    /// The project's theme. `None`: the app's.
    SetProjectTheme(String, Option<String>),
    /// The themes for a session, and for every session of a group.
    SessionTheme(String),
    GroupTheme(String),
    /// The sessions' own theme. `None`: the project's.
    SetSessionTheme(Vec<String>, Option<String>),
    Initials(String),
    /// Close project: asks first while a session runs.
    AskCloseProject(String),
    CloseProject(String, Vec<String>),
    /// Remove project…: always asks.
    AskRemoveProject(String),
    RemoveProject(String, Vec<String>),
    AskRemoveWorktree(String, PathBuf),
    /// Remove the worktree. True: also with uncommitted changes.
    RemoveWorktree(String, PathBuf, bool),
    /// File › Open closed project: the closed projects, and one opened again.
    ClosedMenu,
    OpenClosed(String),
    /// Read a worktree's changes again, and show a project's changes or not.
    RefreshChanges(PathBuf),
    ToggleChanges(String),
    /// Read a folder of the Files section again, and show a project's files or not.
    RefreshFolder(PathBuf),
    ToggleFiles(String),
    /// Select the file in the file manager, and open it as Open with says.
    RevealFile(PathBuf),
    OpenFile(PathBuf),
    /// Show the diff of a row, by its key, and of a worktree's every change.
    ShowDiff(String),
    ReviewChanges(PathBuf),
    /// New group: the layouts for a worktree, and one of them made there.
    GroupSub(String, PathBuf),
    NewGroup(String, PathBuf, usize),
    /// The project's icon: pick a file, or set it. `None`: detect one. Empty: letters only.
    IconChoose(String),
    IconSet(String, Option<String>),
    /// A fleet's menu, the fleet of a project, and a fleet's projects shown or hidden.
    FleetMenu(String),
    SetFleetAsk(String),
    FleetHide(String, bool),
    FleetRenameAsk(String),
    /// Remove fleet: asks first while its Skipper runs.
    FleetRemoveAsk(String),
    FleetRemove(String, Option<String>),
    /// Show or start the Skipper of a project name or `fleet:<name>`, and stop it after a confirm.
    SkipperStart(String),
    Avatar(String),
    AvatarChoices(String, u32),
    AvatarCustom(String, u32),
    AvatarSet(String, u32, Option<String>),
    Watch(String, bool),
    WatchLog,
    AdmiralFolder,
    LedgerToggle,
    ShowGroup(String),
    /// Start it now: the person saw what it takes over, and confirmed.
    SkipperRun(String),
    /// Put the project in the fleet with the takeover the person confirmed.
    JoinFleet(String, String),
    SkipperStopAsk(String),
    /// The project's background image: pick a file, set none, and its opacity.
    BackgroundChoose(String),
    BackgroundNone(String),
    BackgroundOpacity(String),
    /// Put a fleet (true) or a project folder in the open workspace, or take it out.
    WorkspaceSet(bool, String, bool),
    WorkspaceOpen(PathBuf),
    /// File › Open workspace…, Open recent workspace, New and Edit workspace…, Show all projects.
    WorkspaceChoose,
    WorkspaceRecent,
    WorkspaceNew,
    WorkspaceEdit,
    WorkspaceClose,
    WorkspaceSaveAgain,
    /// The From branch of the New worktree dialog.
    PromptFrom(String),
    /// Text size step and whether to always change the app size.
    Font(i32, bool),
    /// Help › Report an issue: the issue page, in the browser.
    ReportIssue,
    /// Help › Open projects.toml: the file, in the system's app for it.
    OpenConfig,
    /// A command of the desktop app with no code in this client. Its item shows, and it is off.
    Absent,
}

impl Act {
    /// The item opens a flyout beside the menu.
    pub fn flyout(&self) -> bool {
        matches!(
            self,
            Act::ProjectSub(..) | Act::ClosedMenu | Act::GroupSub(..) | Act::WorkspaceRecent
        )
    }
}

#[derive(Clone)]
pub struct Item {
    /// An icon name, or an agent kind for a start entry.
    pub icon: Option<&'static str>,
    /// The icon is an agent's glyph, in its own color.
    pub glyph: bool,
    pub flip: bool,
    pub label: String,
    pub hint: String,
    /// The key that picks the item while the menu is open: "w" for Ctrl+Shift+W, "1" for a digit.
    pub key: Option<&'static str>,
    pub danger: bool,
    pub disabled: bool,
    pub act: Act,
}

#[derive(Clone)]
pub enum Entry {
    Head(String),
    /// A 1px rule between groups of items.
    Sep,
    Item(Item),
}

/// The right-click menu of a session row, a pane or a group, and the list of a picker.
#[derive(Default)]
pub struct CtxMenu {
    pub title: String,
    pub entries: Vec<Entry>,
    pub at: Point<Pixels>,
    pub lit: usize,
    /// The project color of its target, for the lit item.
    pub pc: u32,
    /// Typed text hides the items whose name lacks it. The title shows the text.
    pub filter: bool,
    pub query: String,
    /// The menu this one is a flyout of. It shows beside it.
    pub parent: Option<Box<CtxMenu>>,
    /// What the open menu keeps between frames: its scroll, its place and the pointer.
    pub(crate) state: menu::State,
}

impl CtxMenu {
    /// The item passes the typed filter.
    pub fn shows(&self, item: &Item) -> bool {
        !self.filter
            || self.query.is_empty()
            || item
                .label
                .to_lowercase()
                .contains(&self.query.to_lowercase())
    }

    /// The items a key can reach: on, and not hidden by the filter.
    pub(crate) fn live(&self) -> Vec<usize> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| matches!(e, Entry::Item(i) if !i.disabled && self.shows(i)))
            .map(|(i, _)| i)
            .collect()
    }

    /// The custom swatch stays disabled until the color has six hex digits.
    pub(super) fn update_query(&mut self) {
        if let [Entry::Item(i)] = self.entries.as_mut_slice()
            && let Act::AvatarSet(_, _, color) = &mut i.act
        {
            let digits = self.query.strip_prefix('#').unwrap_or(&self.query);
            i.disabled = digits.len() != 6 || !digits.bytes().all(|c| c.is_ascii_hexdigit());
            *color = (!i.disabled).then(|| format!("#{digits}"));
            i.label = format!("Set color #{}", digits);
        }
        self.lit = self.live().first().copied().unwrap_or(0);
    }

    /// Typed text for the filter: the first item that is left is lit.
    pub fn typed(&mut self, text: &str) {
        if !self.filter {
            return;
        }
        if matches!(
            self.entries.as_slice(),
            [Entry::Item(Item {
                act: Act::AvatarSet(..),
                ..
            })]
        ) {
            for c in text.chars() {
                if c == '#' && self.query.is_empty()
                    || c.is_ascii_hexdigit() && self.query.trim_start_matches('#').len() < 6
                {
                    self.query.push(c);
                }
            }
        } else {
            self.query.push_str(text);
        }
        self.update_query();
    }
}

/// The modal for an action that cannot be undone.
pub struct Confirm {
    pub title: String,
    pub body: String,
    pub action: String,
    pub act: Act,
}

/// What a rename edits: a session's name or a group's.
#[derive(Clone, PartialEq)]
pub enum Renaming {
    Session(String),
    Group(String),
}

/// A command of the menus and the palette.
#[derive(Clone)]
pub struct Cmd {
    /// Its menu: "File", "Edit", "View" or "Help".
    pub section: &'static str,
    /// Its name in `app/commands.ts`, such as "cmd.newSession". The menus
    /// find a command by this, never by its words.
    pub id: &'static str,
    pub label: String,
    /// Its key after Ctrl+Shift, or the name of an action whose key has more modifiers.
    pub key: Option<&'static str>,
    pub act: Act,
    /// It can run now.
    pub on: bool,
}

/// One row of the palette.
pub struct Found {
    /// "command", "worktree", or a session's state word.
    pub kind: &'static str,
    pub state: Option<SessionState>,
    pub color: u32,
    pub primary: String,
    pub secondary: String,
    pub meta: String,
    text: String,
    pub act: Act,
}

/// The command palette: the lit row. Its query is the field `inputs::PALETTE`.
#[derive(Default)]
pub struct Palette {
    pub active: usize,
    /// The list's scroll, and the row it last brought into sight.
    scroll: ScrollHandle,
    seen: std::cell::Cell<Option<usize>>,
}

/// `fuzzy` of model.ts: each token's letters in order. More for a run of
/// letters and for the start of a word. Negative: no match.
fn fuzzy(query: &str, text: &str) -> i32 {
    let hay: Vec<char> = text.to_lowercase().chars().collect();
    let mut total = 0;
    for token in query.to_lowercase().split_whitespace() {
        let (mut at, mut prev) = (-1i32, -2i32);
        for ch in token.chars() {
            let from = (at + 1) as usize;
            let Some(found) = hay.iter().skip(from).position(|c| *c == ch) else {
                return -1;
            };
            at = (from + found) as i32;
            total += 1;
            if at == prev + 1 {
                total += 2;
            }
            if at == 0
                || matches!(
                    hay[at as usize - 1],
                    ' ' | '\t' | '/' | '·' | '.' | '_' | '-'
                )
            {
                total += 3;
            }
            prev = at;
        }
    }
    total
}

const ISSUES_URL: &str = "https://github.com/solutionscay/skiff/issues/new";

pub(crate) fn item(icon: &'static str, label: &str, key: Option<&'static str>, act: Act) -> Item {
    Item {
        icon: Some(icon),
        glyph: false,
        flip: false,
        label: label.to_owned(),
        hint: key.map(key_label).unwrap_or_default(),
        key,
        danger: false,
        disabled: false,
        act,
    }
}

/// `keyLabel`: the key of an action as the menus show it. `key` is the key
/// after Ctrl+Shift, or the name of an action whose key has more modifiers.
pub fn key_label(key: &'static str) -> String {
    let named = crate::keys::label_of(key);
    if !named.is_empty() {
        return named;
    }
    // A key the person set in `[keys]` shows in place of the default.
    if let Some(set) = crate::keys::set_label(key) {
        return set;
    }
    let (mods, key) = if cfg!(target_os = "macos") {
        ("⇧⌘", key)
    } else {
        ("Ctrl+Shift+", key)
    };
    let word = match key {
        "enter" => "Enter".to_owned(),
        "up" => "Up".to_owned(),
        "down" => "Down".to_owned(),
        "home" => "Home".to_owned(),
        "f1" => return "F1".to_owned(),
        "," => ",".to_owned(),
        k => k.to_uppercase(),
    };
    format!("{mods}{word}")
}

impl Workspace {
    /// `agentName`: the program of the session's command, else its role.
    pub(crate) fn agent_name(s: &SessionInfo) -> String {
        if s.command.is_empty() {
            return match s.role {
                Role::Agent => "agent",
                Role::Task => "task",
                Role::Server => "server",
                Role::Shell => "shell",
            }
            .to_owned();
        }
        s.command
            .rsplit('/')
            .next()
            .unwrap_or(&s.command)
            .to_owned()
    }

    /// `sessionLabel`: "bash · two".
    fn session_label(&self, i: usize) -> String {
        format!(
            "{} · {}",
            Self::agent_name(&self.screens[i].info),
            self.screens[i].name()
        )
    }

    fn group_of(&self, id: &str) -> Option<&Group> {
        self.connection
            .groups
            .iter()
            .find(|g| g.layout.sessions().iter().any(|s| s == id))
    }

    pub(crate) fn tree_read_only(&self) -> bool {
        self.mode == crate::launch::Mode::Live && (self.remote() || !crate::launch::tree_writes())
    }

    pub(crate) fn send_tree(&mut self, command: Command) {
        if self.tree_read_only() {
            self.error = Some("Live tree is read-only".into());
        } else if self.mode == crate::launch::Mode::Live {
            self.send(Command::Tree(Box::new(command)));
        } else {
            self.send(command);
        }
    }

    /// End session…, or Remove from list… for a session that exited.
    fn end_item(&self, i: usize) -> Item {
        let s = &self.screens[i].info;
        let done = s.state == SessionState::Done;
        Item {
            danger: true,
            disabled: self.tree_read_only(),
            ..item(
                if done {
                    "tools-trash-2"
                } else {
                    "indicators-square-stop"
                },
                if done {
                    "Remove from list…"
                } else {
                    "End session…"
                },
                Some("k"),
                Act::AskEnd(s.id.clone()),
            )
        }
    }

    /// Shell, then the enabled agents, with their digits. `first`: the place
    /// of Shell, 1 when the Skipper stands before it.
    pub(crate) fn launch_items(
        &self,
        first: usize,
        act: impl Fn(Option<Box<AgentInfo>>) -> Act,
        disabled: bool,
    ) -> Vec<Entry> {
        const DIGITS: [&str; 9] = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];
        self.launch_choices()
            .into_iter()
            .enumerate()
            .map(|(i, c)| {
                let (kind, label) = match c {
                    None => ("shell", "Shell".to_owned()),
                    Some(a) => (icons::agent_id_kind(&a.id, &a.command), a.id.clone()),
                };
                Entry::Item(Item {
                    icon: Some(kind),
                    glyph: true,
                    flip: false,
                    label,
                    hint: DIGITS
                        .get(i + first)
                        .copied()
                        .unwrap_or_default()
                        .to_owned(),
                    key: DIGITS.get(i + first).copied(),
                    danger: false,
                    disabled,
                    act: act(c.cloned().map(Box::new)),
                })
            })
            .collect()
    }

    pub(crate) fn open_ctx(
        &mut self,
        title: String,
        entries: Vec<Entry>,
        at: Point<Pixels>,
        pc: u32,
    ) {
        let lit = entries
            .iter()
            .position(|e| matches!(e, Entry::Item(i) if !i.disabled))
            .unwrap_or(0);
        self.menu = None;
        self.ctx = Some(CtxMenu {
            title,
            entries,
            at,
            lit,
            pc,
            ..Default::default()
        });
    }

    /// `rowMenu`: the menu of a session's row.
    pub fn row_menu(&mut self, id: &str, at: Point<Pixels>) {
        let Some(i) = self.find(id) else { return };
        let s = &self.screens[i].info;
        let mut entries = Vec::new();
        if s.coordinator {
            return self.admiral_menu(Some(i), at);
        }
        if self.tree_read_only() {
            entries.push(Entry::Item(item(
                "view-focus",
                "Open session",
                None,
                Act::Show(id.to_owned()),
            )));
        }
        if s.skipper.is_some() {
            entries.extend(self.watch_items(i));
        }
        if self.group_of(id).is_some() {
            entries.push(Entry::Item(Item {
                disabled: self.tree_read_only(),
                ..item(
                    "code-ungroup",
                    "Remove from group",
                    Some("w"),
                    Act::RemoveFromGroup(id.to_owned()),
                )
            }));
        }
        // A project Skipper's name is derived: nothing to type.
        if s.skipper.is_none() {
            entries.push(Entry::Item(Item {
                disabled: self.tree_read_only(),
                ..item(
                    "tools-pencil",
                    "Rename",
                    Some("r"),
                    Act::Rename(id.to_owned()),
                )
            }));
        }
        entries.push(self.theme_item(id));
        if let Some(scope) = &s.skipper {
            entries.push(Entry::Item(Item {
                disabled: self.tree_read_only() || self.remote(),
                ..item(
                    "playback-image",
                    "Avatar…",
                    None,
                    Act::Avatar(scope.clone()),
                )
            }));
        }
        entries.push(Entry::Item(self.end_item(i)));
        self.open_ctx(self.session_label(i), entries, at, self.project_color(None));
    }

    /// `skiffAgentMenu`: no splits, groups or rename.
    pub(crate) fn admiral_menu(&mut self, i: Option<usize>, at: Point<Pixels>) {
        let mut entries = Vec::new();
        if !self.remote() {
            entries.push(Entry::Item(item(
                "documents-folder-open",
                "Show in file manager",
                None,
                Act::AdmiralFolder,
            )));
        }
        if let Some(i) = i {
            let id = self.screens[i].info.id.clone();
            entries.extend(self.watch_items(i));
            entries.push(Entry::Item(item(
                "view-focus",
                if self.focus_mode {
                    "Leave focus mode"
                } else {
                    "Focus mode"
                },
                Some("e"),
                Act::FocusMode(id.clone()),
            )));
            if self.ledger_shown() && !self.tree_read_only() {
                entries.push(Entry::Item(item(
                    "layouts-panel-left",
                    if self.ledger.folded {
                        "Show Ledger"
                    } else {
                        "Hide Ledger"
                    },
                    None,
                    Act::LedgerToggle,
                )));
            }
            entries.push(self.theme_item(&id));
            entries.push(Entry::Item(self.end_item(i)));
        }
        if !entries.is_empty() {
            self.open_ctx(
                self.main_name.clone(),
                entries,
                at,
                self.project_color(None),
            );
        }
    }

    /// `paneMenu`: the menu of a pane. The pane takes the keys first.
    pub fn pane_menu(&mut self, id: &str, at: Point<Pixels>) {
        let Some(i) = self.find(id) else { return };
        self.select(id);
        self.current = Some(format!("session:{id}"));
        self.keys = Keys::Terminal;
        if self.screens[i].info.coordinator {
            return self.admiral_menu(Some(i), at);
        }
        let own = id.to_owned();
        let multi = self.shown_ids().len() > 1;
        let full = self.shown_ids().len() >= 4 || self.live();
        let mut entries = vec![
            Entry::Item(Item {
                flip: true,
                disabled: full,
                ..item(
                    "layouts-panel-left",
                    "Add pane right…",
                    Some("d"),
                    Act::SplitMenu(own.clone(), SplitDir::Row),
                )
            }),
            Entry::Item(Item {
                disabled: full,
                ..item(
                    "layouts-panel-bottom",
                    "Add pane below…",
                    Some("s"),
                    Act::SplitMenu(own.clone(), SplitDir::Col),
                )
            }),
        ];
        if self.screens[i].info.skipper.is_none() {
            entries.push(Entry::Item(Item {
                disabled: self.live(),
                ..item(
                    "tools-pencil",
                    "Rename",
                    Some("r"),
                    Act::Rename(own.clone()),
                )
            }));
        }
        if multi {
            let max = self.maximized.is_some();
            entries.push(Entry::Item(item(
                if max { "view-restore" } else { "view-maximize" },
                if max { "Restore pane" } else { "Maximize pane" },
                Some("enter"),
                Act::Maximize(own.clone()),
            )));
        }
        entries.push(Entry::Item(item(
            "view-focus",
            if self.focus_mode {
                "Leave focus mode"
            } else {
                "Focus mode"
            },
            Some("e"),
            Act::FocusMode(own.clone()),
        )));
        entries.push(self.theme_item(&own));
        entries.push(Entry::Item(Item {
            // The dialog's own key opens it: no letter picks the item.
            key: None,
            disabled: self.remote(),
            ..item(
                "documents-file",
                "Files…",
                Some("images"),
                Act::Key("images"),
            )
        }));
        if multi {
            entries.push(Entry::Item(Item {
                disabled: self.live(),
                ..item(
                    "code-ungroup",
                    "Remove from group",
                    Some("w"),
                    Act::ClosePane(own.clone()),
                )
            }));
        }
        entries.push(Entry::Item(self.end_item(i)));
        self.open_ctx(self.session_label(i), entries, at, self.project_color(None));
    }

    /// `splitMenu`: what to start in the new pane, in this pane's worktree.
    fn split_menu(&mut self, id: &str, dir: SplitDir, at: Point<Pixels>) {
        let Some(i) = self.find(id) else { return };
        let s = &self.screens[i].info;
        let place = match self.session_place(s) {
            Some(pl) => {
                let w = crate::worktrees(&self.projects[pl.project])[pl.worktree];
                w.branch
                    .clone()
                    .unwrap_or_else(|| crate::base_name(&w.path))
            }
            None => crate::base_name(&s.cwd),
        };
        let own = id.to_owned();
        let mut entries = vec![Entry::Head(format!("NEW IN {}", place.to_uppercase()))];
        entries.extend(self.launch_items(0, |n| Act::SplitStart(own.clone(), dir, n), self.live()));
        let title = if dir == SplitDir::Row {
            "Add pane right:"
        } else {
            "Add pane below:"
        };
        self.open_ctx(title.to_owned(), entries, at, self.project_color(None));
    }

    /// `groupCloseEntries`: Ungroup, and Kill all sessions… while it has one.
    fn group_close_items(&self, g: &Group) -> Vec<Entry> {
        let has = g.layout.sessions().iter().any(|s| self.find(s).is_some());
        let mut out = vec![Entry::Item(Item {
            disabled: self.tree_read_only(),
            ..item(
                "code-ungroup",
                "Ungroup",
                Some("w"),
                Act::Ungroup(g.id.clone()),
            )
        })];
        if has {
            out.push(Entry::Item(Item {
                danger: true,
                disabled: self.tree_read_only(),
                ..item(
                    "indicators-square-stop",
                    "Kill all sessions…",
                    Some("k"),
                    Act::AskKillGroup(g.id.clone()),
                )
            }));
        }
        out
    }

    /// `groupMenu`: start in the group, rename it, drop it or kill its sessions.
    pub fn group_menu(&mut self, gid: &str, at: Point<Pixels>) {
        let Some(g) = self.connection.groups.iter().find(|g| g.id == gid).cloned() else {
            return;
        };
        let ids = g.layout.sessions();
        let cwd = g.cwd.as_ref().map(PathBuf::from).or_else(|| {
            let i = ids.iter().find_map(|id| self.find(id))?;
            Some(self.screens[i].info.cwd.clone())
        });
        let place = match cwd.as_deref().and_then(|c| self.place(c)) {
            Some(pl) => {
                let w = crate::worktrees(&self.projects[pl.project])[pl.worktree];
                w.branch
                    .clone()
                    .unwrap_or_else(|| crate::base_name(&w.path))
            }
            None => cwd.as_deref().map_or("home".to_owned(), crate::base_name),
        };
        let filled = ids.iter().filter(|id| self.find(id).is_some()).count();
        let full = crate::first_slot(&g.layout).is_none() && filled >= 4;
        let own = g.id.clone();
        let mut entries = Vec::new();
        if self.tree_read_only() {
            entries.push(Entry::Item(item(
                "code-group",
                "Open group",
                None,
                Act::ShowGroup(own.clone()),
            )));
        }
        entries.push(Entry::Head(format!("NEW IN {}", place.to_uppercase())));
        entries.extend(self.launch_items(
            0,
            |n| Act::GroupStart(own.clone(), n),
            full || self.tree_read_only(),
        ));
        entries.push(Entry::Head("GROUP".into()));
        entries.push(Entry::Item(Item {
            disabled: self.tree_read_only(),
            ..item(
                "tools-pencil",
                "Rename",
                Some("r"),
                Act::RenameGroup(g.id.clone()),
            )
        }));
        entries.push(self.group_theme_item(&g.id));
        entries.extend(self.group_close_items(&g));
        let pc = self.project_color(None);
        self.open_ctx(format!("Group: {}", g.name), entries, at, pc);
    }

    /// `deleteKeyMenu`: Delete or Backspace on a row. One way to remove it
    /// runs at once (it asks first). With more, a menu at the row asks which.
    pub fn delete_key(&mut self, at: Point<Pixels>) {
        let Some(row) = self.current.clone() else {
            return;
        };
        if let Some(gid) = row.strip_prefix("group:") {
            let Some(g) = self.connection.groups.iter().find(|g| g.id == gid).cloned() else {
                return;
            };
            let entries = self.group_close_items(&g);
            let pc = self.project_color(None);
            return self.open_ctx(format!("Group: {}", g.name), entries, at, pc);
        }
        let Some(id) = row.strip_prefix("session:") else {
            return;
        };
        let Some(i) = self.find(id) else { return };
        if self.group_of(id).is_none() {
            return self.ask_end(id);
        }
        let entries = vec![
            Entry::Item(Item {
                disabled: self.tree_read_only(),
                ..item(
                    "code-ungroup",
                    "Remove from group",
                    Some("w"),
                    Act::RemoveFromGroup(id.to_owned()),
                )
            }),
            Entry::Item(self.end_item(i)),
        ];
        self.open_ctx(self.session_label(i), entries, at, self.project_color(None));
    }

    /// End session…: a running session asks once more.
    fn ask_end(&mut self, id: &str) {
        let Some(i) = self.find(id) else { return };
        if self.tree_read_only() {
            return;
        }
        let s = &self.screens[i].info;
        let name = self.task_title(s);
        if let Some(scope) = Self::skipper_scope(s).map(str::to_owned) {
            return self.ask_stop_skipper(&scope);
        }
        self.confirm = Some(if s.state == SessionState::Done {
            Confirm {
                title: format!("Remove {name}?"),
                body:
                    "This session has already exited. Removing it clears it from the session list."
                        .into(),
                action: "Remove session".into(),
                act: Act::End(id.to_owned()),
            }
        } else {
            Confirm {
                title: format!("End {name}?"),
                body: if s.coordinator {
                    self.skipper_end_body(s)
                } else {
                    format!(
                        "Stops {} and removes the session. Its unsaved work in the terminal is lost.",
                        Self::agent_name(s)
                    )
                },
                action: "End session".into(),
                act: Act::End(id.to_owned()),
            }
        });
    }

    /// The session a key acts on: the highlighted session row, else the focused pane.
    fn key_session(&self) -> Option<String> {
        self.current
            .as_deref()
            .and_then(|c| c.strip_prefix("session:"))
            .map(str::to_owned)
            .or_else(|| self.active.clone())
    }

    /// Runs an action. The key, the menu item and the palette entry all come here.
    pub fn run(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.ctx.take();
        // A menu that opens from an item opens where that menu shows.
        let at = from
            .as_ref()
            .map_or(point(px(300.), px(56.)), CtxMenu::place);
        // Open recent workspace opens beside its menu, as the other flyouts do.
        let under = (act == Act::WorkspaceRecent)
            .then(|| from.as_ref().map(CtxMenu::copy))
            .flatten();
        let act = match self.project_act(act, from, at, window, cx) {
            Some(act) => act,
            None => return,
        };
        let act = match self.fleet_act(act, at, cx) {
            Some(act) => act,
            None => {
                if let (Some(under), Some(m)) = (under, &mut self.ctx)
                    && m.parent.is_none()
                {
                    m.parent = Some(Box::new(under));
                }
                return;
            }
        };
        let act = match self.theme_act(act, at, cx) {
            Some(act) => act,
            None => return,
        };
        match act {
            Act::Key(key) => self.app_key(key, window, cx),
            Act::Rename(id) => self.start_rename(Renaming::Session(id)),
            Act::RenameGroup(id) => self.start_rename(Renaming::Group(id)),
            Act::ClosePane(id) => self.close_pane(&id),
            Act::RemoveFromGroup(id) => self.detach_row(&id),
            Act::AskEnd(id) => self.ask_end(&id),
            Act::End(id) => {
                if !self.tree_read_only() {
                    self.send_tree(Command::Kill(vec![id]));
                }
            }
            Act::Ungroup(gid) => self.ungroup(&gid),
            Act::AskKillGroup(gid) => {
                let Some(g) = self.connection.groups.iter().find(|g| g.id == gid) else {
                    return;
                };
                let ids: Vec<_> = g
                    .layout
                    .sessions()
                    .into_iter()
                    .filter(|id| self.find(id).is_some())
                    .collect();
                let running = ids
                    .iter()
                    .filter_map(|id| self.find(id))
                    .filter(|&i| self.screens[i].info.state != SessionState::Done)
                    .count();
                if running == 0 {
                    return self.run(Act::KillGroup(ids), window, cx);
                }
                let mut body = if running == 1 {
                    "This stops 1 running process and deletes its session. Unsaved work in it is lost.\nThe group goes when its last session ends.".to_owned()
                } else {
                    format!(
                        "This stops {running} running processes and deletes their sessions. Unsaved work in them is lost.\nThe group goes when its last session ends."
                    )
                };
                for i in ids.iter().filter_map(|id| self.find(id)) {
                    let s = &self.screens[i].info;
                    body.push_str(&format!("\n{}", self.task_title(s)));
                    if self.has_own_row(s) {
                        body.push_str(&format!(" · {}", self.skipper_end_body(s)));
                    }
                }
                self.confirm = Some(Confirm {
                    title: "Kill all sessions in this group?".into(),
                    body,
                    action: "Kill all sessions".into(),
                    act: Act::KillGroup(ids),
                });
            }
            Act::KillGroup(ids) => {
                if !self.tree_read_only() && !ids.is_empty() {
                    self.send_tree(Command::Kill(ids));
                }
            }
            Act::SplitMenu(id, dir) => self.split_menu(&id, dir, at),
            Act::SplitStart(id, dir, choice) => {
                let Some(i) = self.find(&id) else { return };
                self.select(&id);
                let cwd = match self.session_place(&self.screens[i].info) {
                    Some(pl) => crate::worktrees(&self.projects[pl.project])[pl.worktree]
                        .path
                        .clone(),
                    None => self.screens[i].info.cwd.clone(),
                };
                self.start(cwd, choice.map(|a| *a), Some(dir));
            }
            Act::GroupStart(gid, choice) => {
                let Some(g) = self.connection.groups.iter().find(|g| g.id == gid).cloned() else {
                    self.error = Some("Group closed".into());
                    return;
                };
                let ids = g.layout.sessions();
                let target = g
                    .focus
                    .filter(|f| ids.contains(f) && self.find(f).is_some())
                    .or_else(|| ids.iter().find(|id| self.find(id).is_some()).cloned());
                let cwd = g
                    .cwd
                    .map(PathBuf::from)
                    .or_else(|| Some(self.screens[self.find(target.as_ref()?)?].info.cwd.clone()))
                    .or_else(|| (!self.remote()).then(dirs::home_dir).flatten());
                let Some(cwd) = cwd else {
                    self.error = Some("Group folder unavailable".into());
                    return;
                };
                let choice = choice.map(|a| *a);
                let place = if let Some(slot) = crate::first_slot(&g.layout) {
                    if self.starting.contains_key(&slot) || self.tree_read_only() {
                        return;
                    }
                    self.starting.insert(
                        slot.clone(),
                        choice.as_ref().map_or("shell".into(), |a| a.id.clone()),
                    );
                    crate::daemon::Placement::Slot { group: gid, slot }
                } else if let Some(session) = target {
                    crate::daemon::Placement::Split(crate::daemon::Split {
                        session,
                        dir: SplitDir::Row,
                        group: Some(gid),
                    })
                } else {
                    self.error = Some("Group has no available pane".into());
                    return;
                };
                self.start_tree_session(cwd, choice, Some(place));
            }
            Act::Maximize(id) => {
                self.select(&id);
                self.toggle_maximize();
            }
            Act::FocusMode(id) => {
                self.select(&id);
                self.toggle_focus_mode();
            }
            Act::ShowGroup(id) => self.show_group(&id),
            Act::Show(id) => {
                if self.find(&id).is_none() {
                    self.error = Some("Session closed".into());
                    return;
                }
                self.show_session(&id);
                self.keys = Keys::Terminal;
            }
            Act::Child(id) => self.show_child(&id, true),
            Act::Worktree(project, path) => {
                self.selected_project = Some(project.clone());
                self.folds.remove(&format!("project:{project}"));
                let key = path.display().to_string();
                self.current = Some(if self.rows.borrow().contains(&key) {
                    key
                } else {
                    format!("project:{project}")
                });
                self.keys = Keys::Tree;
            }
            Act::Settings => self.open_settings(cx),
            Act::Shortcuts => self.open_info(crate::menubar::Info::Keys),
            Act::About => self.open_info(crate::menubar::Info::About),
            Act::BarMenu(name) => self.bar_menu(name, at),
            Act::Pick(key, value) => self.settings_pick(&key, &value, cx),
            Act::SettingsTab(tab) => self.open_settings_at(tab, cx),
            Act::Admiral => match self.admiral() {
                Some(i) => {
                    let id = self.screens[i].info.id.clone();
                    self.show_session(&id);
                    self.keys = Keys::Terminal;
                }
                None => self.open_crew(None),
            },
            Act::SidebarView => self.skippers_view = !self.skippers_view,
            Act::Quit => cx.quit(),
            Act::Font(step, app) => self.font_key(step, app, cx),
            Act::ReportIssue => cx.open_url(ISSUES_URL),
            Act::OpenConfig => self.bg(
                cx,
                || {
                    skiff_core::open::open_default(&skiff_core::config::config_path())
                        .map_err(|e| e.to_string())
                },
                |this, result, _| {
                    if let Err(e) = result {
                        this.error = Some(e);
                    }
                },
            ),
            _ => self.error = Some("Action unavailable".into()),
        }
    }

    // A row can belong to a group that is not on screen.
    fn detach_row(&mut self, id: &str) {
        let Some(mut group) = self.group_of(id).cloned() else {
            self.error = Some("Session is no longer grouped".into());
            return;
        };
        let Some(layout) = group
            .layout
            .without(id)
            .filter(|l| l.sessions().iter().any(|s| !skiff_core::group::is_slot(s)))
        else {
            return self.ungroup(&group.id);
        };
        if group.focus.as_deref() == Some(id) {
            group.focus = layout
                .sessions()
                .into_iter()
                .find(|s| !skiff_core::group::is_slot(s));
        }
        group.layout = layout;
        self.send_tree(Command::SaveGroup(group));
    }

    /// `ungroup`: the group goes. Its sessions keep running, and the focused one shows alone.
    fn ungroup(&mut self, gid: &str) {
        if self.tree_read_only() {
            return;
        }
        let shown = self.group.as_deref() == Some(gid);

        self.send_tree(Command::DeleteGroup(gid.to_owned()));
        if shown {
            self.group = None;
            if let Some(id) = self.active.clone() {
                self.current = Some(format!("session:{id}"));
            }
        }
        if self.current.as_deref() == Some(&format!("group:{gid}")) {
            self.current = self.active.as_ref().map(|a| format!("session:{a}"));
        }
    }

    /// Ctrl+Shift+K: the highlighted session, or every session of a highlighted group.
    pub fn end_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let group = self
            .current
            .as_deref()
            .and_then(|c| c.strip_prefix("group:"))
            .map(str::to_owned);
        match group {
            Some(gid) => self.run(Act::AskKillGroup(gid), window, cx),
            None => {
                if let Some(id) = self.key_session() {
                    self.ask_end(&id);
                }
            }
        }
    }

    /// Ctrl+Shift+R and F2: rename the highlighted session or group.
    pub fn rename_key(&mut self) {
        let Some(row) = self.current.clone() else {
            return;
        };
        if let Some(gid) = row.strip_prefix("group:") {
            self.start_rename(Renaming::Group(gid.to_owned()));
        } else if let Some(id) = self.key_session() {
            self.start_rename(Renaming::Session(id));
        }
    }

    pub fn start_rename(&mut self, what: Renaming) {
        if self.tree_read_only() {
            return;
        }
        let text = match &what {
            Renaming::Session(id) => {
                let Some(i) = self.find(id) else { return };
                let s = &self.screens[i].info;
                // The Skiff agent's name is in Settings, and a Skipper's name is derived.
                if s.coordinator || s.skipper.is_some() {
                    return;
                }
                s.name
                    .clone()
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| self.screens[i].name())
            }
            Renaming::Group(gid) => {
                let Some(g) = self.connection.groups.iter().find(|g| g.id == *gid) else {
                    return;
                };
                g.name.clone()
            }
        };
        // The tree shows the field: the chrome comes back first.
        self.leave_modes();
        self.skippers_view = false;
        self.back = (self.keys.clone(), self.current.clone());
        self.renaming = Some(what);
        self.input_open_selected(crate::inputs::RENAME, &text);
    }

    /// Enter, or a press away, ends the rename with the typed name. `keep` false: Esc.
    pub fn finish_rename(&mut self, keep: bool) {
        let Some(what) = self.renaming.take() else {
            return;
        };
        let text = self.input_text(crate::inputs::RENAME).to_owned();
        self.inputs_clear(crate::inputs::RENAME);
        if keep {
            match what {
                // An empty name gives the session its terminal title again.
                Renaming::Session(id) => self.send_tree(Command::Rename(id, text)),
                Renaming::Group(gid) => {
                    let name = text.trim().to_owned();
                    if let Some(g) = self.connection.groups.iter().find(|g| g.id == gid)
                        && !name.is_empty()
                        && name != g.name
                    {
                        let mut g = g.clone();
                        g.name = name;
                        self.send_tree(Command::SaveGroup(g));
                    }
                }
            }
        }
        // Back to the row or the terminal that had the keys.
        self.keys = self.back.0.clone();
    }

    /// The field of the row in rename, as the tree draws it.
    pub fn rename_field(
        &self,
        what: &Renaming,
        mono: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let look = crate::inputs::Look {
            mono,
            size: 13.,
            medium: false,
        };
        (self.renaming.as_ref() == Some(what)).then(|| {
            self.input_el(
                crate::inputs::RENAME,
                look,
                self.tokens.text,
                "",
                window,
                cx,
            )
        })
    }

    /// The search cell of the top bar: one soft field, 32px high, that opens the palette.
    pub fn search_cell(&self, window: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.tokens;
        let width = f32::from(window.viewport_size().width);
        div()
            .id("open-switcher")
            .h_full()
            .flex_1()
            .min_w_0()
            .max_w(px(560.))
            .ml(px((width / 2. - 280. - 356.).max(0.)))
            .flex()
            .items_center()
            .cursor_pointer()
            .child(
                div()
                    .w_full()
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(16.))
                    .rounded(px(6.))
                    .bg(rgba_of(t.text, 0.06))
                    .text_color(rgb(t.text_3))
                    .child(
                        svg()
                            .path(icons::path("search"))
                            .size(px(15.))
                            .flex_none()
                            .text_color(rgb(t.text_3)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child("Jump to project, worktree, or session"),
                    )
                    .child(
                        div()
                            .flex_none()
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(rgb(t.rule_strong))
                            .font_family("JetBrains Mono")
                            .text_size(px(11.))
                            .text_color(rgb(t.text_2))
                            .child(key_label("p")),
                    ),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_palette();
                cx.notify();
            }))
    }
}
