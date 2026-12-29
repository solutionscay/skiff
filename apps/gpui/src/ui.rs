//! What opens over the window: the context menu, the confirm dialog, the
//! command palette and the inline rename, as `ui/menu.ts`, `ui/confirm.ts`,
//! `ui/switcher.ts` and `workspace/rename.ts` do them. Each entry carries an
//! [`Act`]; a key, a menu item and a palette entry run the same one.
use std::path::PathBuf;

use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, Point, Stateful, StatefulInteractiveElement, Styled, Window, anchored,
    deferred, div, point, prelude::FluentBuilder, px, rgb, svg,
};
use skiff_core::{
    group::{Group, SplitDir},
    session::{Role, SessionInfo, SessionState},
};

use crate::{Keys, Workspace, daemon::Command, icons, tree::rgba_of};

/// One thing the app does, with its target.
#[derive(Clone, PartialEq)]
pub enum Act {
    /// An action of the keymap, by its key after Ctrl+Shift: "t", "enter", "up".
    Key(&'static str),
    Rename(String),
    RenameGroup(String),
    RemoveFromGroup(String),
    /// End session…: asks first.
    AskEnd(String),
    End(String),
    Ungroup(String),
    /// Kill all sessions…: asks first while one runs.
    AskKillGroup(String),
    KillGroup(String),
    /// The second step of Add pane: the list of what to start.
    SplitMenu(String, SplitDir),
    /// Start the launch choice `usize` beside the session.
    SplitStart(String, SplitDir, usize),
    /// Start the launch choice in the group: its first empty pane, else a new pane on the right.
    GroupStart(String, usize),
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
    StartAt(PathBuf, usize),
    NewWorktree(String),
    Reveal(PathBuf),
    CopyPath(PathBuf),
    ProjectColor(String),
    ProjectTheme(String),
    /// The project's theme. `None`: the app's.
    SetProjectTheme(String, Option<String>),
    Initials(String),
    /// Close project: asks first while a session runs.
    AskCloseProject(String),
    CloseProject(String),
    /// Remove project…: always asks.
    AskRemoveProject(String),
    RemoveProject(String),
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
    FleetRemove(String),
    /// Show or start the Skipper of a project name or `fleet:<name>`, and stop it after a confirm.
    SkipperStart(String),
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
    fn live(&self) -> Vec<usize> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| matches!(e, Entry::Item(i) if !i.disabled && self.shows(i)))
            .map(|(i, _)| i)
            .collect()
    }

    /// Typed text for the filter: the first item that is left is lit.
    pub fn typed(&mut self, text: &str) {
        if !self.filter {
            return;
        }
        self.query.push_str(text);
        self.lit = self.live().first().copied().unwrap_or(0);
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

/// A command: its menu, its words, its key after Ctrl+Shift, what it runs, and whether it can run now.
pub type Cmd = (&'static str, String, Option<&'static str>, Act, bool);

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

/// `keyLabel`: the key of an action as the menus show it.
pub fn key_label(key: &'static str) -> String {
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

    /// End session…, or Remove from list… for a session that exited.
    fn end_item(&self, i: usize) -> Item {
        let s = &self.screens[i].info;
        let done = s.state == SessionState::Done;
        Item {
            danger: true,
            disabled: self.live(),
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
        act: impl Fn(usize) -> Act,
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
                    act: act(i),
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
        if self.group_of(id).is_some() {
            entries.push(Entry::Item(Item {
                disabled: self.live(),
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
                disabled: self.live(),
                ..item(
                    "tools-pencil",
                    "Rename",
                    Some("r"),
                    Act::Rename(id.to_owned()),
                )
            }));
        }
        entries.push(Entry::Item(self.end_item(i)));
        self.open_ctx(self.session_label(i), entries, at, self.project_color(None));
    }

    /// `skiffAgentMenu`: no splits, groups or rename.
    fn admiral_menu(&mut self, i: Option<usize>, at: Point<Pixels>) {
        let Some(i) = i else { return };
        let id = self.screens[i].info.id.clone();
        let entries = vec![
            Entry::Item(item(
                "view-focus",
                if self.focus_mode {
                    "Leave focus mode"
                } else {
                    "Focus mode"
                },
                Some("e"),
                Act::FocusMode(id.clone()),
            )),
            Entry::Item(self.end_item(i)),
        ];
        self.open_ctx(self.session_label(i), entries, at, self.project_color(None));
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
        if multi {
            entries.push(Entry::Item(Item {
                disabled: self.live(),
                ..item(
                    "code-ungroup",
                    "Remove from group",
                    Some("w"),
                    Act::RemoveFromGroup(own.clone()),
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
            disabled: self.live(),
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
                disabled: self.live(),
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
        let mut entries = vec![Entry::Head(format!("NEW IN {}", place.to_uppercase()))];
        entries.extend(self.launch_items(
            0,
            |n| Act::GroupStart(own.clone(), n),
            full || self.live(),
        ));
        entries.push(Entry::Head("GROUP".into()));
        entries.push(Entry::Item(Item {
            disabled: self.live(),
            ..item(
                "tools-pencil",
                "Rename",
                Some("r"),
                Act::RenameGroup(g.id.clone()),
            )
        }));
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
                disabled: self.live(),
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
        if self.live() {
            return;
        }
        let s = &self.screens[i].info;
        let name = self.screens[i].name();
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
                body: format!(
                    "Stops {} and removes the session. Its unsaved work in the terminal is lost.",
                    Self::agent_name(s)
                ),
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
        let at = from.as_ref().map_or(point(px(300.), px(56.)), |m| m.at);
        let act = match self.project_act(act, from, at, window, cx) {
            Some(act) => act,
            None => return,
        };
        let act = match self.fleet_act(act, at, cx) {
            Some(act) => act,
            None => return,
        };
        match act {
            Act::Key(key) => self.app_key(key, window, cx),
            Act::Rename(id) => self.start_rename(Renaming::Session(id)),
            Act::RenameGroup(id) => self.start_rename(Renaming::Group(id)),
            Act::RemoveFromGroup(id) => self.close_pane(&id),
            Act::AskEnd(id) => self.ask_end(&id),
            Act::End(id) => {
                if !self.live() {
                    self.send(Command::Kill(vec![id]));
                }
            }
            Act::Ungroup(gid) => self.ungroup(&gid),
            Act::AskKillGroup(gid) => {
                let Some(g) = self.connection.groups.iter().find(|g| g.id == gid) else {
                    return;
                };
                let running = g
                    .layout
                    .sessions()
                    .iter()
                    .filter_map(|id| self.find(id))
                    .filter(|&i| self.screens[i].info.state != SessionState::Done)
                    .count();
                if running == 0 {
                    return self.run(Act::KillGroup(gid), window, cx);
                }
                let body = if running == 1 {
                    "This stops 1 running process and deletes its session. Unsaved work in it is lost.\nThe group goes when its last session ends.".to_owned()
                } else {
                    format!(
                        "This stops {running} running processes and deletes their sessions. Unsaved work in them is lost.\nThe group goes when its last session ends."
                    )
                };
                self.confirm = Some(Confirm {
                    title: "Kill all sessions in this group?".into(),
                    body,
                    action: "Kill all sessions".into(),
                    act: Act::KillGroup(gid),
                });
            }
            Act::KillGroup(gid) => {
                let ids: Vec<String> = self
                    .connection
                    .groups
                    .iter()
                    .find(|g| g.id == gid)
                    .map(|g| g.layout.sessions())
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|id| self.find(id).is_some())
                    .collect();
                if !self.live() && !ids.is_empty() {
                    self.send(Command::Kill(ids));
                }
            }
            Act::SplitMenu(id, dir) => self.split_menu(&id, dir, at),
            Act::SplitStart(id, dir, n) => {
                let Some(i) = self.find(&id) else { return };
                self.select(&id);
                let cwd = match self.session_place(&self.screens[i].info) {
                    Some(pl) => crate::worktrees(&self.projects[pl.project])[pl.worktree]
                        .path
                        .clone(),
                    None => self.screens[i].info.cwd.clone(),
                };
                if let Some(choice) = self.launch_choices().get(n).map(|c| c.cloned()) {
                    self.start(cwd, choice, Some(dir));
                }
            }
            Act::GroupStart(gid, n) => {
                let Some(g) = self.connection.groups.iter().find(|g| g.id == gid).cloned() else {
                    return;
                };
                if self.group.as_deref() != Some(gid.as_str()) {
                    self.show_group(&gid);
                }
                if let Some(slot) = crate::first_slot(&g.layout) {
                    return self.fill_slot(&slot, n);
                }
                let ids = g.layout.sessions();
                let target = g
                    .focus
                    .clone()
                    .filter(|f| self.find(f).is_some())
                    .or_else(|| ids.into_iter().find(|id| self.find(id).is_some()));
                if let Some(target) = target {
                    self.run(Act::SplitStart(target, SplitDir::Row, n), window, cx);
                }
            }
            Act::Maximize(id) => {
                self.select(&id);
                self.toggle_maximize();
            }
            Act::FocusMode(id) => {
                self.select(&id);
                self.toggle_focus_mode();
            }
            Act::Show(id) => {
                self.show_session(&id);
                self.keys = Keys::Terminal;
            }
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
            // `project_act` took every other action.
            _ => {}
        }
    }

    /// `ungroup`: the group goes. Its sessions keep running, and the focused one shows alone.
    fn ungroup(&mut self, gid: &str) {
        if self.live() {
            return;
        }
        let shown = self.group.as_deref() == Some(gid);
        self.connection.groups.retain(|g| g.id != gid);
        self.send(Command::DeleteGroup(gid.to_owned()));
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
        if self.live() {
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
        self.input_open(crate::inputs::RENAME, crate::field::Field::selected(text));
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
                Renaming::Session(id) => self.send(Command::Rename(id, text)),
                Renaming::Group(gid) => {
                    let name = text.trim().to_owned();
                    if let Some(g) = self.connection.groups.iter_mut().find(|g| g.id == gid)
                        && !name.is_empty()
                        && name != g.name
                    {
                        g.name = name;
                        let g = g.clone();
                        self.send(Command::SaveGroup(g));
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
        let look = crate::field::Look {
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

    // ---- The context menu ----

    pub fn ctx_key(
        &mut self,
        key: &str,
        shortcut: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = &mut self.ctx else { return };
        let live = menu.live();
        let at = live.iter().position(|i| *i == menu.lit);
        if key == "backspace" && menu.filter && !menu.query.is_empty() {
            menu.query.pop();
            menu.lit = menu.live().first().copied().unwrap_or(0);
            return;
        }
        // A key that an item shows picks that item. Enter always picks the lit one.
        let by_hint = (key != "enter" || !shortcut)
            .then(|| {
                menu.entries.iter().find_map(|e| match e {
                    Entry::Item(i) if !i.disabled && i.key == Some(key) => {
                        let digit = key.len() == 1 && key.as_bytes()[0].is_ascii_digit();
                        (digit != shortcut).then(|| i.act.clone())
                    }
                    _ => None,
                })
            })
            .flatten();
        match key {
            "escape" => {
                self.ctx = None;
                self.keys = self.back.0.clone();
            }
            // A flyout closes to its menu.
            "left" if menu.parent.is_some() => {
                self.ctx = menu.parent.take().map(|m| *m);
            }
            "right" => {
                if let Some(Entry::Item(i)) = menu.entries.get(menu.lit)
                    && !i.disabled
                    && i.act.flyout()
                {
                    let act = i.act.clone();
                    self.run(act, window, cx);
                }
            }
            "down" if !live.is_empty() => menu.lit = live[at.map_or(0, |i| (i + 1) % live.len())],
            "up" if !live.is_empty() => {
                menu.lit = live[at.map_or(0, |i| (i + live.len() - 1) % live.len())]
            }
            "space" if menu.filter => {}
            "enter" | "space" => {
                if let Some(Entry::Item(i)) = menu.entries.get(menu.lit)
                    && !i.disabled
                {
                    let act = i.act.clone();
                    self.run(act, window, cx);
                }
            }
            _ => {
                if let Some(act) = by_hint {
                    self.run(act, window, cx);
                }
            }
        }
    }

    pub fn ctx_view(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let menu = self.ctx.as_ref()?;
        // The direct menu under a flyout takes the pointer. The ones under it only show.
        let mut under = Vec::new();
        let mut next = menu.parent.as_deref();
        while let Some(parent) = next {
            under.push(self.ctx_panel(parent, under.len() + 1, window, cx));
            next = parent.parent.as_deref();
        }
        under.reverse();
        Some(
            div()
                .children(under)
                .child(self.ctx_panel(menu, 0, window, cx))
                .into_any_element(),
        )
    }

    /// One menu. `depth` 0: it has the keys. 1: the menu under a flyout: the
    /// pointer on another of its items closes the flyout. More: it only shows.
    fn ctx_panel(
        &self,
        menu: &CtxMenu,
        depth: usize,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let pc = menu.pc;
        let top = depth == 0;
        let list = div()
            .id(("ctx-menu", depth))
            .w(px(320.))
            .flex()
            .flex_col()
            .rounded(px(8.))
            .overflow_hidden()
            .bg(rgb(t.bg_panel))
            .border_1()
            .border_color(rgb(t.rule_strong))
            .shadow_lg()
            .occlude()
            .child(
                div()
                    .h(px(32.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(px(16.))
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(t.text_3))
                    .truncate()
                    .child(if menu.query.is_empty() {
                        menu.title.clone()
                    } else {
                        format!("{}: {}", menu.title, menu.query)
                    }),
            );
        // A long list scrolls inside the window.
        let room = (f32::from(window.viewport_size().height) - 64.).max(120.);
        let mut body = div()
            .id(("ctx-body", depth))
            .flex()
            .flex_col()
            .max_h(px(room))
            .overflow_y_scroll();
        let mut after_item = false;
        for (n, entry) in menu.entries.iter().enumerate() {
            match entry {
                Entry::Sep => {
                    body = body.child(div().h(px(1.)).flex_none().bg(rgb(t.rule)));
                }
                Entry::Head(words) => {
                    body = body.child(
                        div()
                            .h(px(28.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .px(px(16.))
                            .bg(rgb(t.bg))
                            .border_b_1()
                            .when(after_item, |d| d.border_t_1())
                            .border_color(rgb(t.rule))
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(t.text_dim))
                            .child(words.clone()),
                    );
                    after_item = false;
                }
                Entry::Item(i) if !menu.shows(i) => {}
                Entry::Item(i) => {
                    after_item = true;
                    let lit = n == menu.lit && !i.disabled;
                    let ink = if i.danger { t.error_text } else { t.text };
                    let bar = if i.danger { t.error_text } else { pc };
                    let icon_ink = if i.glyph {
                        t.ink(icons::agent_color(i.icon.unwrap_or("other")))
                    } else if i.danger {
                        t.error_text
                    } else if lit {
                        t.text_2
                    } else {
                        t.text_dim
                    };
                    let act = i.act.clone();
                    let flyout = i.act.flyout();
                    let disabled = i.disabled;
                    let over = act.clone();
                    body = body.child(
                        div()
                            .id(gpui::SharedString::from(format!("ctx-item-{depth}-{n}")))
                            .h(px(40.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .px(px(16.))
                            .text_color(rgb(ink))
                            .when(i.disabled, |d| d.opacity(0.4))
                            .when(!i.disabled, |d| d.cursor_pointer())
                            .when(lit, |d| {
                                d.bg(rgba_of(bar, if i.danger { 0.12 } else { 0.22 }))
                                    .border_l_2()
                                    .border_color(rgb(bar))
                                    .pl(px(14.))
                            })
                            .child(
                                div()
                                    .w(px(14.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .children(i.icon.map(|name| {
                                        svg()
                                            .path(icons::path(name))
                                            .size(px(14.))
                                            .text_color(rgb(icon_ink))
                                            .when(i.flip, |s| {
                                                s.with_transformation(gpui::Transformation::scale(
                                                    gpui::size(-1., 1.),
                                                ))
                                            })
                                    })),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(13.))
                                    .child(i.label.clone()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .max_w(px(180.))
                                    .truncate()
                                    .font_family("JetBrains Mono")
                                    .text_size(px(11.))
                                    .text_color(rgb(if i.danger {
                                        t.error_text
                                    } else {
                                        t.text_dim
                                    }))
                                    .child(i.hint.clone()),
                            )
                            .when(flyout, |d| {
                                d.child(
                                    svg()
                                        .path(icons::path("chevron"))
                                        .size(px(14.))
                                        .flex_none()
                                        .text_color(rgb(t.text_dim))
                                        .with_transformation(gpui::Transformation::rotate(
                                            gpui::radians(-std::f32::consts::FRAC_PI_2),
                                        )),
                                )
                            })
                            .on_mouse_move(cx.listener(move |this, _, window, cx| {
                                let Some(m) = &mut this.ctx else { return };
                                if depth > 1 {
                                } else if !top {
                                    // Back on the menu under the flyout.
                                    if m.parent.as_ref().is_some_and(|p| p.lit != n)
                                        && let Some(mut parent) = m.parent.take()
                                    {
                                        parent.lit = n;
                                        this.ctx = Some(*parent);
                                        cx.notify();
                                    }
                                } else if m.lit != n {
                                    m.lit = n;
                                    // An item with a flyout opens it under the pointer.
                                    if flyout && !disabled {
                                        this.run(over.clone(), window, cx);
                                    }
                                    cx.notify();
                                }
                            }))
                            .when(!i.disabled && top, |d| {
                                d.on_click(cx.listener(move |this, _, window, cx| {
                                    this.run(act.clone(), window, cx);
                                    cx.notify();
                                }))
                            }),
                    );
                }
            }
        }
        deferred(
            anchored()
                .position(menu.at)
                .snap_to_window_with_margin(px(8.))
                .child(list.child(body)),
        )
        .with_priority(if top { 3 } else { 2 })
        .into_any_element()
    }

    // ---- The confirm dialog ----

    pub fn confirm_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        match key {
            "enter" => {
                if let Some(c) = self.confirm.take() {
                    self.run(c.act, window, cx);
                }
            }
            "escape" => {
                // Cancel changes nothing: a drop that waited for this confirm is dropped.
                self.confirm = None;
                self.pending_drop = None;
            }
            _ => {}
        }
    }

    pub fn confirm_view(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.tokens;
        let c = self.confirm.as_ref()?;
        // A takeover's confirm starts something: its button is the main one, not the red one.
        let go = matches!(c.act, Act::SkipperRun(..) | Act::JoinFleet(..));
        let button = |id: &'static str| {
            div()
                .id(id)
                .flex_1()
                .min_w_0()
                .h(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .cursor_pointer()
                .text_size(px(13.))
        };
        let pressed = rgba_of(t.text, 0.14);
        Some(
            div()
                .id("confirm-overlay")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(t.scrim())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.confirm = None;
                        this.pending_drop = None;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("confirm-panel")
                        .w(px(480.))
                        .flex()
                        .flex_col()
                        .rounded(px(8.))
                        .overflow_hidden()
                        .bg(rgb(t.bg_panel))
                        .border_1()
                        .border_color(rgb(t.rule_strong))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .h(px(56.))
                                .flex()
                                .items_center()
                                .px(px(20.))
                                .border_b_1()
                                .border_color(rgb(t.rule))
                                .text_size(px(16.))
                                .font_weight(FontWeight::BOLD)
                                .truncate()
                                .child(c.title.clone()),
                        )
                        .child(
                            div()
                                .px(px(20.))
                                .py(px(16.))
                                .border_b_1()
                                .border_color(rgb(t.rule))
                                .text_size(px(13.))
                                .line_height(px(21.))
                                .text_color(rgb(t.text_2))
                                .flex()
                                .flex_col()
                                .children(
                                    c.body
                                        .lines()
                                        .map(|l| div().min_h(px(21.)).child(l.to_owned())),
                                ),
                        )
                        .child(
                            div()
                                .h(px(56.))
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .px(px(20.))
                                .child(
                                    button("confirm-cancel")
                                        .bg(t.btn_fill())
                                        .hover(move |s| s.bg(pressed))
                                        .text_color(rgb(t.text))
                                        .child("Cancel")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.confirm = None;
                                            this.pending_drop = None;
                                            this.pending_drop = None;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    button("confirm-act")
                                        .bg(rgb(if go { t.text } else { t.danger }))
                                        .hover(move |s| {
                                            s.bg(rgb(if go {
                                                crate::theme::mix(t.text, t.bg, 0.14)
                                            } else {
                                                crate::theme::mix(t.danger, 0xffffff, 0.1)
                                            }))
                                        })
                                        .text_color(rgb(if go { t.bg } else { t.danger_text }))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(c.action.clone())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            if let Some(c) = this.confirm.take() {
                                                this.run(c.act, window, cx);
                                            }
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    // ---- The command palette ----

    /// `paletteCommands`: every command that can run now, then the sessions and the worktrees.
    /// The commands of the menu bar and the palette, in menu order: the
    /// section, the words, the key after Ctrl+Shift, what it runs, and whether it can run now.
    pub fn commands(&self) -> Vec<Cmd> {
        let s = self.key_session().and_then(|id| self.find(&id));
        let shown = self
            .active
            .as_ref()
            .is_some_and(|a| self.shown_ids().contains(a));
        let live = self.live();
        let named = s.is_some_and(|i| {
            let info = &self.screens[i].info;
            !info.coordinator && info.skipper.is_none()
        });
        let grouped = self
            .active
            .as_ref()
            .is_some_and(|a| self.shown_group().is_some() && self.shown_ids().contains(a));
        let mut cmds: Vec<Cmd> = vec![
            (
                "File",
                "New session…".into(),
                Some("t"),
                Act::Key("t"),
                !live && self.target_worktree().is_some(),
            ),
            (
                "File",
                "New worktree…".into(),
                Some("n"),
                Act::Key("n"),
                !live
                    && self
                        .key_project()
                        .and_then(|n| self.projects.iter().find(|p| p.name == n))
                        .is_some_and(|p| {
                            p.kind != skiff_core::project::ProjectKind::Folder && p.error.is_none()
                        }),
            ),
            (
                "File",
                "New workspace…".into(),
                None,
                Act::WorkspaceNew,
                !live,
            ),
            (
                "File",
                "Open workspace…".into(),
                None,
                Act::WorkspaceChoose,
                !live,
            ),
            (
                "File",
                "Open recent workspace".into(),
                None,
                Act::WorkspaceRecent,
                !live,
            ),
            (
                "File",
                "Edit workspace…".into(),
                None,
                Act::WorkspaceEdit,
                !live && self.workspace.is_some(),
            ),
            (
                "File",
                "Show all projects".into(),
                None,
                Act::WorkspaceClose,
                self.workspace.is_some(),
            ),
            (
                "File",
                "Open closed project".into(),
                None,
                Act::ClosedMenu,
                !live && !self.closed.is_empty(),
            ),
            (
                "File",
                "Add project…".into(),
                Some("o"),
                Act::Key("o"),
                !live,
            ),
            ("File", "Settings".into(), Some(","), Act::Settings, true),
            ("File", "Quit".into(), Some("q"), Act::Quit, true),
            ("Edit", "Copy".into(), Some("c"), Act::Key("c"), s.is_some()),
            (
                "Edit",
                "Paste".into(),
                Some("v"),
                Act::Key("v"),
                s.is_some(),
            ),
            (
                "Edit",
                "Rename session".into(),
                Some("r"),
                Act::Key("r"),
                named && !live,
            ),
            (
                "Edit",
                "End session…".into(),
                Some("k"),
                Act::Key("k"),
                s.is_some() && !live,
            ),
            (
                "View",
                "Next session".into(),
                Some("down"),
                Act::Key("down"),
                true,
            ),
            (
                "View",
                "Previous session".into(),
                Some("up"),
                Act::Key("up"),
                true,
            ),
            (
                "View",
                "Main worktree".into(),
                Some("home"),
                Act::Key("home"),
                true,
            ),
            (
                "View",
                "Add pane right…".into(),
                Some("d"),
                Act::Key("d"),
                shown && !live,
            ),
            (
                "View",
                "Add pane below…".into(),
                Some("s"),
                Act::Key("s"),
                shown && !live,
            ),
            (
                "View",
                "Remove from group".into(),
                Some("w"),
                Act::Key("w"),
                grouped && !live,
            ),
        ];
        if let Some(g) = self.shown_group() {
            for e in self.group_close_items(g) {
                if let Entry::Item(i) = e {
                    cmds.push(("View", i.label, None, i.act, !i.disabled));
                }
            }
        }
        let admiral = if self.admiral().is_some() {
            "Show"
        } else {
            "Start"
        };
        cmds.extend([
            (
                "View",
                "Next waiting".to_owned(),
                Some("j"),
                Act::Key("j"),
                true,
            ),
            (
                "View",
                format!("{admiral} {}", self.main_name),
                None,
                Act::Admiral,
                self.admiral().is_some() || !live,
            ),
            (
                "View",
                if self.skippers_view {
                    "Show tree"
                } else {
                    "Show Skippers"
                }
                .to_owned(),
                None,
                Act::SidebarView,
                true,
            ),
            (
                "View",
                if self.focus_mode {
                    "Leave focus mode"
                } else {
                    "Focus mode"
                }
                .to_owned(),
                Some("e"),
                Act::Key("e"),
                self.focus_mode || shown,
            ),
            (
                "View",
                if self.maximized.is_some() {
                    "Restore pane"
                } else {
                    "Maximize pane"
                }
                .to_owned(),
                Some("enter"),
                Act::Key("enter"),
                self.maximized.is_some() || shown,
            ),
        ]);
        cmds.extend([
            (
                "View",
                "Command palette".to_owned(),
                Some("p"),
                Act::Key("p"),
                true,
            ),
            (
                "View",
                "Back to last session".to_owned(),
                Some("b"),
                Act::Key("b"),
                self.previous.is_some(),
            ),
            (
                "View",
                "Bigger text".to_owned(),
                Some("="),
                Act::Key("="),
                s.is_some(),
            ),
            (
                "View",
                "Smaller text".to_owned(),
                Some("-"),
                Act::Key("-"),
                s.is_some(),
            ),
            (
                "View",
                "Reset text size".to_owned(),
                Some("0"),
                Act::Key("0"),
                s.is_some(),
            ),
            (
                "Help",
                "Keyboard shortcuts".to_owned(),
                Some("f1"),
                Act::Shortcuts,
                true,
            ),
            ("Help", "About Skiff".to_owned(), None, Act::About, true),
        ]);
        cmds
    }

    pub fn palette_items(&self) -> Vec<Found> {
        let t = self.tokens;
        let cmds = self.commands();
        let mut out: Vec<Found> = cmds
            .into_iter()
            .filter(|c| c.4 && c.3 != Act::Key("p"))
            .map(|(section, primary, key, act, _)| Found {
                kind: "command",
                state: None,
                color: t.text_3,
                text: format!("{section} {primary}"),
                primary,
                secondary: section.to_owned(),
                meta: key.map(key_label).unwrap_or_default(),
                act,
            })
            .collect();
        // Sessions: the ones that wait first, then the latest output.
        let mut order: Vec<usize> = (0..self.screens.len()).collect();
        order.sort_by(|&a, &b| {
            let (a, b) = (&self.screens[a].info, &self.screens[b].info);
            let rank = |s: &SessionInfo| match s.state {
                SessionState::Waiting => 0,
                SessionState::Working => 1,
                SessionState::Idle => 2,
                SessionState::Done => 3,
            };
            rank(a)
                .cmp(&rank(b))
                .then(b.last_output_at.cmp(&a.last_output_at))
                .then(a.id.cmp(&b.id))
        });
        for i in order {
            let s = &self.screens[i].info;
            let place = self.session_place(s);
            let whereabouts = match place {
                Some(pl) => {
                    let p = &self.projects[pl.project];
                    let w = crate::worktrees(p)[pl.worktree];
                    format!(
                        "{} / {}",
                        p.name,
                        w.branch
                            .clone()
                            .unwrap_or_else(|| crate::base_name(&w.path))
                    )
                }
                None => format!("other / {}", s.cwd.display()),
            };
            let word = match s.state {
                SessionState::Waiting => "waiting",
                SessionState::Working => "working",
                SessionState::Idle => "idle",
                SessionState::Done => "done",
            };
            let primary = self.session_label(i);
            out.push(Found {
                kind: word,
                state: Some(s.state),
                color: self.project_color(place.map(|pl| &self.projects[pl.project])),
                text: format!("{whereabouts} {primary} {word}"),
                primary,
                secondary: whereabouts,
                meta: if matches!(s.state, SessionState::Waiting | SessionState::Idle) {
                    word.to_owned()
                } else {
                    String::new()
                },
                act: Act::Show(s.id.clone()),
            });
        }
        for p in &self.projects {
            if p.kind == skiff_core::project::ProjectKind::Folder {
                continue;
            }
            for (wi, w) in p.worktrees.iter().enumerate() {
                let mut branch = w
                    .branch
                    .clone()
                    .unwrap_or_else(|| crate::base_name(&w.path));
                // `namesFor`: a name that two worktrees share shows with its folder.
                let shared = self
                    .projects
                    .iter()
                    .flat_map(|x| &x.worktrees)
                    .filter(|x| x.branch.as_deref() == Some(branch.as_str()))
                    .count()
                    > 1;
                if shared {
                    branch = format!("{branch} · {}", w.path.display());
                }
                let n = self
                    .screens
                    .iter()
                    .filter(|s| {
                        self.session_place(&s.info).is_some_and(|pl| {
                            self.projects[pl.project].name == p.name && pl.worktree == wi
                        })
                    })
                    .count();
                out.push(Found {
                    kind: "worktree",
                    state: None,
                    color: self.project_color(Some(p)),
                    text: format!("{} / {branch} worktree", p.name),
                    primary: branch,
                    secondary: p.name.clone(),
                    meta: format!("{n} session{}", if n == 1 { "" } else { "s" }),
                    act: Act::Worktree(p.name.clone(), w.path.clone()),
                });
            }
        }
        out
    }

    /// The rows for the query: all of them, or the fuzzy matches by score. Fifty at most.
    fn palette_found(&self) -> Vec<Found> {
        let all = self.palette_items();
        if self.palette.is_none() {
            return all;
        }
        let q = self.input_text(crate::inputs::PALETTE).trim();
        if q.is_empty() {
            return all.into_iter().take(50).collect();
        }
        let mut scored: Vec<(i32, usize, Found)> = all
            .into_iter()
            .enumerate()
            .filter_map(|(i, f)| {
                let score = fuzzy(q, &f.text);
                (score >= 0).then_some((score, i, f))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        scored.into_iter().take(50).map(|x| x.2).collect()
    }

    pub fn toggle_palette(&mut self) {
        if self.palette.take().is_some() {
            self.inputs_clear(crate::inputs::PALETTE);
            self.keys = self.back.0.clone();
            return;
        }
        self.menu = None;
        self.ctx = None;
        self.back = (self.keys.clone(), self.current.clone());
        self.palette = Some(Palette::default());
        self.input_open(crate::inputs::PALETTE, crate::field::Field::new(""));
    }

    /// The palette's own keys: the arrows move, Enter runs the lit row, Escape closes.
    pub fn palette_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.palette_found().len();
        let Some(p) = &mut self.palette else { return };
        match key {
            "down" if n > 0 => p.active = (p.active + 1) % n,
            "up" if n > 0 => p.active = (p.active + n - 1) % n,
            "enter" | "escape" => {
                let at = p.active;
                let act = (key == "enter")
                    .then(|| self.palette_found().into_iter().nth(at).map(|f| f.act))
                    .flatten();
                self.palette = None;
                self.inputs_clear(crate::inputs::PALETTE);
                self.keys = self.back.0.clone();
                if let Some(act) = act {
                    self.run(act, window, cx);
                }
            }
            _ => {}
        }
    }

    pub fn palette_view(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.tokens;
        let p = self.palette.as_ref()?;
        let found = self.palette_found();
        let width = f32::from(window.viewport_size().width);
        // Over the search cell of the top bar; a narrow window centers it.
        let (left, panel) = if width <= 900. {
            (((width - 560.) / 2.).max(0.), width.min(560.))
        } else {
            let left = (355f32).max(width / 2. - 280.);
            (left, (560f32).min(width - 355.))
        };
        let kbd = |word: &'static str| {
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
                .child(word)
        };
        let mut list = div()
            .id("sw-list")
            .max_h(px(400.))
            .overflow_y_scroll()
            .flex()
            .flex_col();
        if found.is_empty() {
            list = list.child(
                div()
                    .h(px(40.))
                    .flex()
                    .items_center()
                    .px(px(16.))
                    .text_color(rgb(t.text_3))
                    .child("No match"),
            );
        }
        for (i, f) in found.into_iter().enumerate() {
            let on = i == p.active;
            let dot = f.state.map(|s| match s {
                SessionState::Waiting => t.waiting,
                SessionState::Working => t.working,
                SessionState::Done => t.done,
                SessionState::Idle => t.text_dim,
            });
            list = list.child(
                div()
                    .id(("sw-row", i))
                    .h(px(40.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(16.))
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .cursor_pointer()
                    .when(on, |d| {
                        d.bg(rgba_of(f.color, 0.15))
                            .border_l_3()
                            .border_color(rgb(f.color))
                            .pl(px(13.))
                    })
                    .child(div().size(px(8.)).flex_none().bg(rgb(f.color)))
                    .child(
                        div()
                            .w(px(72.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(11.))
                            .text_color(rgb(t.text_3))
                            .children(dot.map(|c| div().size(px(8.)).flex_none().bg(rgb(c))))
                            .child(f.kind),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family("JetBrains Mono")
                            .text_color(rgb(t.text))
                            .child(f.primary),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(rgb(t.text_3))
                            .child(f.secondary),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(rgb(t.text_dim))
                            .child(f.meta),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        if let Some(p) = &mut this.palette {
                            p.active = i;
                        }
                        this.palette_key("enter", window, cx);
                        cx.notify();
                    })),
            );
        }
        let hint = |keys: Vec<&'static str>, word: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .children(keys.into_iter().map(kbd))
                .child(word)
        };
        Some(
            div()
                .id("switcher")
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba_of(t.bg_deep, 0.7))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.palette = None;
                        this.inputs_clear(crate::inputs::PALETTE);
                        this.keys = this.back.0.clone();
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("sw-panel")
                        .absolute()
                        .top_0()
                        .left(px(left))
                        .w(px(panel))
                        .flex()
                        .flex_col()
                        .bg(rgb(t.bg_panel))
                        .border_1()
                        .border_color(rgb(t.rule_strong))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .h(px(48.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .px(px(16.))
                                .bg(rgb(t.bg_raised))
                                .border_b_1()
                                .border_color(rgb(t.rule))
                                .text_size(px(14.))
                                .child(self.input_el(
                                    crate::inputs::PALETTE,
                                    crate::field::Look {
                                        mono: false,
                                        size: 14.,
                                        medium: false,
                                    },
                                    t.text,
                                    "Jump to project, worktree, or session",
                                    window,
                                    cx,
                                ))
                                .child(kbd("Esc")),
                        )
                        .child(list)
                        .child(
                            div()
                                .h(px(32.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(16.))
                                .px(px(16.))
                                .border_t_1()
                                .border_color(rgb(t.rule))
                                .text_size(px(11.))
                                .text_color(rgb(t.text_3))
                                .child(hint(vec!["↑", "↓"], "move"))
                                .child(hint(vec!["Enter"], "focus"))
                                .child(hint(vec!["Esc"], "close")),
                        ),
                )
                .into_any_element(),
        )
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

/// A quiet icon button of the top bar, such as the settings gear.
pub fn bar_button(
    id: &'static str,
    icon: &'static str,
    ink: u32,
    fill: gpui::Hsla,
) -> Stateful<Div> {
    div()
        .id(id)
        .group(id)
        .w(px(40.))
        .h_full()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .child(
            div()
                .size(px(28.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .group_hover(id, move |s| s.bg(fill))
                .child(
                    svg()
                        .path(icons::path(icon))
                        .size(px(16.))
                        .text_color(rgb(ink)),
                ),
        )
}
