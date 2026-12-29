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

macro_rules! host_fields {
    ($($field:ident: $ty:ty = $init:expr,)*) => {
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
                Self {connection,generation,socket,started,down:false,$($field:$init,)*}
            }

            pub fn exchange(&mut self, window: &mut Workspace) {
                use std::mem::swap;
                swap(&mut self.connection,&mut window.connection);
                swap(&mut self.generation,&mut window.hosts.generation);
                swap(&mut self.down,&mut window.hosts.down);
                swap(&mut self.socket,&mut window.socket);
                swap(&mut self.started,&mut window.started);
                $(swap(&mut self.$field,&mut window.$field);)*
            }
        }
    }
}
host_fields! {
    screens: Vec<Screen> = Default::default(),
    active: Option<String> = Default::default(),
    awaiting_selection: bool = false,
    group: Option<String> = Default::default(),
    current: Option<String> = Default::default(),
    tree_selection: crate::tree_selection::Selection = Default::default(),
    projects: Vec<Project> = Default::default(),
    inventory: Vec<Project> = Default::default(),
    agents: Option<Vec<AgentInfo>> = Default::default(),
    folds: HashSet<String> = Default::default(),
    slot_scroll: std::cell::RefCell<HashMap<String, ScrollHandle>> = Default::default(),
    project_themes: HashMap<String, String> = Default::default(),
    avatars: HashMap<String, (u32, Option<String>)> = Default::default(),
    faces: std::cell::RefCell<HashMap<String, std::sync::Arc<Image>>> = Default::default(),
    previous: Option<String> = Default::default(),
    removing: std::collections::HashSet<PathBuf> = Default::default(),
    changes: HashMap<PathBuf, skiff_core::git::Changes> = Default::default(),
    changes_asked: std::cell::RefCell<std::collections::HashSet<PathBuf>> = Default::default(),
    changes_stale: std::cell::RefCell<std::collections::HashSet<PathBuf>> = Default::default(),
    changes_open: HashSet<String> = Default::default(),
    tools: Vec<Screen> = Default::default(),
    peek: Option<peek::Peek> = Default::default(),
    peek_gen: u64 = Default::default(),
    peek_row: Option<String> = Default::default(),
    parked: HashMap<String, peek::Tool> = Default::default(),
    orphans: HashMap<String, (String, String)> = Default::default(),
    peek_saved: std::cell::RefCell<String> = Default::default(),
    released: HashSet<String> = Default::default(),
    previews: std::cell::RefCell<HashMap<String, peek::Preview>> = Default::default(),
    listings: HashMap<PathBuf, Result<skiff_core::files::Listing, String>> = Default::default(),
    files_reading: std::cell::RefCell<std::collections::HashSet<PathBuf>> = Default::default(),
    files_open: HashSet<String> = Default::default(),
    folders_open: HashSet<String> = Default::default(),
    pending_group: Option<String> = Default::default(),
    icons: HashMap<String, PathBuf> = Default::default(),
    fleets_hidden: HashSet<String> = Default::default(),
    skipper_wanted: Option<String> = Default::default(),
    add_to_fleet: Option<String> = Default::default(),
    workspace: Option<workspace::Doc> = Default::default(),
    editing: Option<workspace::Editing> = Default::default(),
    workspace_restored: bool = true,
    failed_recent: Option<(String, String)> = None,
    workspace_fresh: bool = Default::default(),
    tree_drop: Option<drag::TreeDrop> = Default::default(),
    pending_drop: Option<(Vec<String>, drag::TreeDrop)> = Default::default(),
    naming_fleet: Option<(String, Option<String>)> = Default::default(),
    workspace_pick: Option<String> = Default::default(),
    closed: Vec<Project> = Default::default(),
    dragging: Option<String> = Default::default(),
    divider: Option<(String, Bounds<Pixels>)> = Default::default(),
    marked: String = Default::default(),
    error: Option<String> = Default::default(),
    selected_project: Option<String> = Default::default(),
    just_added: Option<String> = Default::default(),
    agent_pick: Option<String> = Default::default(),
    admiral_wanted: bool = Default::default(),
    slot_lit: usize = Default::default(),
    starting: HashMap<String, String> = Default::default(),
    rows: std::cell::RefCell<Vec<String>> = Default::default(),
    foldable: std::cell::RefCell<HashSet<String>> = Default::default(),
    focus_mode: bool = false,
    maximized: Option<String> = Default::default(),
    seen: Vec<String> = Default::default(),
    memory: Option<u64> = Default::default(),
    main_name: String = "Admiral".into(),
    skipper_word: String = "Skipper".into(),
    skippers_order: Vec<String> = Default::default(),
    admiral_seen: Option<(String, std::time::Instant)> = None,
    ledger: ledger::Ledger = ledger::Ledger::new(),
    mission: mission::Mission = mission::Mission::new(),
    keys: Keys = Keys::Terminal,
    find: Option<find::Find> = Default::default(),
    renaming: Option<ui::Renaming> = Default::default(),
    ctx: Option<ui::CtxMenu> = Default::default(),
    confirm: Option<ui::Confirm> = Default::default(),
    prompt: Option<prompt::Prompt> = Default::default(),
    theme_pick: Option<theme_picker::Pick> = Default::default(),
    color: Option<prompt::ColorPick> = Default::default(),
    opacity: Option<(String, u8)> = Default::default(),
    back: (Keys, Option<String>) = (Keys::Terminal,None),
}
