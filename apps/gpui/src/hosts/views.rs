//! A parked Host keeps its grids, tree, and outstanding requests. Exchange
//! only Host state. The window, settings and shared controls stay in place.
use crate::{
    AgentInfo, Connection, Keys, Project, Screen, Workspace, drag, find, ledger, mission, peek,
    prompt, theme_picker, ui, workspace,
};
use gpui::{Bounds, Image, Pixels, ScrollHandle};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

// Expand the same fields directly on Workspace and View so callers can borrow
// individual fields. The first group gets its initial values from Workspace::new.
// A new parked Host uses the defaults in both groups.
macro_rules! host_fields {
    ($emit:ident; $($window:tt)*) => {
        $emit! {
            { $($window)* }
            startup {
                screens: Vec<Screen> = Default::default(),
                /// The focused session.
                active: Option<String> = Default::default(),
                /// The current tree row: `project:<name>`, a worktree path, or `session:<id>`.
                current: Option<String> = Default::default(),
                /// The sessions of the peek: commands with no row and no pane.
                tools: Vec<Screen> = Default::default(),
                /// File tools of this client's last run that still run, by request: the
                /// session and the program. Their row shows them again.
                orphans: HashMap<String, (String, String)> = Default::default(),
                folders_open: HashSet<String> = Default::default(),
                /// Fleets that hide their projects.
                fleets_hidden: HashSet<String> = Default::default(),
                /// Only the initial Host attempts to reopen the last workspace.
                workspace_restored: bool = true,
            }
            shared {
                /// The inventory lost the focused session. Only a new pick can take the keys.
                awaiting_selection: bool = false,
                /// The group on screen, by id. `None`: the active session alone.
                group: Option<String> = Default::default(),
                tree_selection: crate::tree_selection::Selection = Default::default(),
                /// The last Skipper on this Host, independent of the pane and Tree cursor.
                last_skipper: Option<crate::side::skippers::Pin> = None,
                projects: Vec<Project> = Default::default(),
                /// The person's own projects not added here yet.
                inventory: Vec<Project> = Default::default(),
                agents: Option<Vec<AgentInfo>> = Default::default(),
                folds: HashSet<String> = Default::default(),
                /// Where the tiles of each empty pane scrolled to.
                slot_scroll: std::cell::RefCell<HashMap<String, ScrollHandle>> = Default::default(),
                /// The theme id for each project.
                project_themes: HashMap<String, String> = Default::default(),
                /// Each Skipper's face choice by scope.
                avatars: HashMap<String, (u32, Option<String>)> = Default::default(),
                faces: std::cell::RefCell<HashMap<String, std::sync::Arc<Image>>> = Default::default(),
                /// The session shown before this one, for Back.
                previous: Option<String> = Default::default(),
                /// The worktrees git removes now.
                removing: std::collections::HashSet<PathBuf> = Default::default(),
                /// Cached changes, pending reads and paths to read again.
                changes: HashMap<PathBuf, skiff_core::git::Changes> = Default::default(),
                changes_asked: std::cell::RefCell<std::collections::HashSet<PathBuf>> = Default::default(),
                changes_stale: std::cell::RefCell<std::collections::HashSet<PathBuf>> = Default::default(),
                /// Worktrees whose last read failed: no count shows for them.
                changes_failed: HashSet<PathBuf> = Default::default(),
                /// When each worktree's changes last changed: the newest changed
                /// file here, else the read that first saw the new list.
                changes_when: HashMap<PathBuf, std::time::SystemTime> = Default::default(),
                /// The current preview, its generation and the last row checked.
                peek: Option<peek::Peek> = Default::default(),
                peek_gen: u64 = Default::default(),
                peek_row: Option<String> = Default::default(),
                /// File tools kept running off screen while another row is current, by request.
                parked: HashMap<String, peek::Tool> = Default::default(),
                /// What `peek_tools` in the store holds, so it is written only on a change.
                peek_saved: std::cell::RefCell<String> = Default::default(),
                /// Apps let go from the peek. Their session goes when they exit.
                released: HashSet<String> = Default::default(),
                /// What each row previews, as the rows last drew. A redraw of the tree
                /// replaces entries and never clears them: a preview keeps its row.
                previews: std::cell::RefCell<HashMap<String, peek::Preview>> = Default::default(),
                /// Cached folder listings and pending reads.
                listings: HashMap<PathBuf, Result<skiff_core::files::Listing, String>> = Default::default(),
                files_reading: std::cell::RefCell<std::collections::HashSet<PathBuf>> = Default::default(),
                /// An empty pane of a group this window just made: the group shows when skiffd lists it.
                pending_group: Option<String> = Default::default(),
                /// Each project's icon file, by project name.
                icons: HashMap<String, PathBuf> = Default::default(),
                /// The requested Skipper by scope and the target fleet for a new project.
                skipper_wanted: Option<String> = Default::default(),
                /// Send task… or New session in project…, and the session it started.
                task_dialog: Option<crate::task_dialog::Dialog> = Default::default(),
                task_show: Option<String> = Default::default(),
                add_to_fleet: Option<String> = Default::default(),
                /// The open workspace and its New or Edit dialog.
                workspace: Option<workspace::Doc> = Default::default(),
                editing: Option<workspace::Editing> = Default::default(),
                /// The failed open message and the recent file it can remove.
                failed_recent: Option<(String, String)> = None,
                /// A workspace just opened: its saved pick is the project to show.
                workspace_fresh: bool = Default::default(),
                /// The drop under the pointer while a row is in the air, and a drop that
                /// waits for the takeover its confirm asks about.
                tree_drop: Option<drag::TreeDrop> = Default::default(),
                pending_drop: Option<(Vec<String>, drag::TreeDrop)> = Default::default(),
                /// The fleet a drop just made, whose head shows a name field, and the field's fault.
                naming_fleet: Option<(String, Option<String>)> = Default::default(),
                /// The project picked when the workspace's file was last read or
                /// written: a pick after it is saved, the one at open is not.
                workspace_pick: Option<String> = Default::default(),
                /// The closed projects, for File › Open closed project.
                closed: Vec<Project> = Default::default(),
                dragging: Option<String> = Default::default(),
                /// A pane divider under the pointer's press: the split's path in the
                /// group's layout ("a" and "b" from the root), and its box on screen.
                divider: Option<(String, Bounds<Pixels>)> = Default::default(),
                marked: String = Default::default(),
                error: Option<String> = Default::default(),
                /// The peek error that offers Find a tool.
                tool_fault: Option<String> = None,
                /// `S.selectedProject`: the project of the last focused pane or picked
                /// project row. The app wears its theme.
                selected_project: Option<String> = Default::default(),
                /// The project added last, until a session starts: the welcome page names it.
                just_added: Option<String> = Default::default(),
                /// The agent that Settings names for the Skiff agent.
                agent_pick: Option<String> = Default::default(),
                /// The Skiff agent was asked to start: its pane shows when its session arrives.
                admiral_wanted: bool = Default::default(),
                /// The lit tile of the empty pane with the keys.
                slot_lit: usize = Default::default(),
                /// Empty panes whose session is starting, with what starts.
                starting: HashMap<String, String> = Default::default(),
                /// The tree's row keys in the order of the last render, and the rows that fold.
                rows: std::cell::RefCell<Vec<String>> = Default::default(),
                foldable: std::cell::RefCell<HashSet<String>> = Default::default(),
                /// Focus mode hides the tree, the top bar and the status bar.
                focus_mode: bool = false,
                /// Maximize shows only this pane of the view.
                maximized: Option<String> = Default::default(),
                /// The sessions shown at the last render. Focus mode ends when none stays.
                seen: Vec<String> = Default::default(),
                /// The client's and the daemon's memory in MB, for the status bar.
                memory: Option<u64> = Default::default(),
                /// The Skiff agent's name ("Admiral") and the word for a Skipper.
                main_name: String = "Admiral".into(),
                skipper_word: String = "Skipper".into(),
                skippers_order: Vec<String> = Default::default(),
                admiral_seen: Option<(String, std::time::Instant)> = None,
                /// The Ledger beside a Skipper's pane, and the Skipper split.
                ledger: ledger::Ledger = ledger::Ledger::new(),
                /// Mission control: the crew as a picture over the window.
                mission: mission::Mission = mission::Mission::new(),
                keys: Keys = Keys::Terminal,
                /// The find bar of the terminal, while it is open.
                find: Option<find::Find> = Default::default(),
                renaming: Option<ui::Renaming> = Default::default(),
                ctx: Option<ui::CtxMenu> = Default::default(),
                confirm: Option<ui::Confirm> = Default::default(),
                /// The dialog that asks for a branch or initials.
                prompt: Option<prompt::Prompt> = Default::default(),
                /// The theme dialog of a project, a group or a session.
                theme_pick: Option<theme_picker::Pick> = Default::default(),
                color: Option<prompt::ColorPick> = Default::default(),
                /// The project and the percentage on the opacity slider.
                opacity: Option<(String, u8)> = Default::default(),
                /// Where the keys were before a palette or a rename took them.
                back: (Keys, Option<String>) = (Keys::Terminal, None),
            }
        }
    };
}
pub(crate) use host_fields;

macro_rules! define_view {
    ({} startup { $($startup:tt)* } shared { $($shared:tt)* }) => {
        define_view! { $($startup)* $($shared)* }
    };
    ($($(#[$doc:meta])* $field:ident: $ty:ty = $init:expr,)*) => {
        pub(super) struct View {
            pub connection: Connection,
            pub generation: u64,
            pub down: bool,
            socket: String,
            started: bool,
            $(pub(super) $field: $ty,)*
        }

        impl View {
            pub fn new(connection: Connection, generation: u64, socket: String, started: bool) -> Self {
                Self {
                    connection, generation, socket, started,
                    down: false,
                    $($field: $init,)*
                }
            }

            pub fn exchange(&mut self, window: &mut Workspace) {
                use std::mem::swap;
                swap(&mut self.connection, &mut window.connection);
                swap(&mut self.generation, &mut window.hosts.generation);
                swap(&mut self.down, &mut window.hosts.down);
                swap(&mut self.socket, &mut window.socket);
                swap(&mut self.started, &mut window.started);
                $(swap(&mut self.$field, &mut window.$field);)*
            }
        }
    };
}
host_fields! { define_view; }
