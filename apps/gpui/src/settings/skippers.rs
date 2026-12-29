//! Settings › Skippers, as `appearance/skiffAgentSettings.ts` draws it: one
//! table, one row for each Skipper with its face, name, agent, model and
//! instructions. The Admiral first, with its Continue on restore row, then
//! the row all project and fleet Skippers take their agent and model from,
//! then each of them: the running ones, and the Not running group that folds.
use std::{
    collections::HashMap,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::Result;
use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Pixels, Point, Styled, Transformation, Window, div, prelude::FluentBuilder, px,
    rgb, svg,
};
use skiff_client::skipper::{self, FileStatus, Scope, Status};
use skiff_core::{
    config::{self, SkiffAgent, SkiffAgentKey},
    open::{self, Plan},
    project::AgentInfo,
    session::SessionInfo,
    tasks,
};

use super::{
    kit::{Btn, Col},
    stops::Kind,
};
use crate::{
    Workspace, icons,
    inputs::Look,
    theme::mix,
    tree::rgba_of,
    ui::{Act, Confirm, CtxMenu, Entry, Item},
};

/// The first part of the keys of the page's fields and pickers.
const KEY: &str = "set.skippers.";

/// One day in ms.
const DAY: u64 = 86_400_000;

/// `.g-skip.with-used .set-row`: Skipper, Agent, Model, Last used, Instructions, actions.
const COLS: [Col; 6] = [
    Col::W(300.),
    Col::W(190.),
    Col::W(190.),
    Col::W(120.),
    Col::Grow,
    Col::W(170.),
];
/// `.g-skip .set-row`: the table without Last used.
const OLD: [Col; 5] = [
    Col::W(300.),
    Col::W(190.),
    Col::W(190.),
    Col::Grow,
    Col::W(170.),
];
/// `.set-cont`: the words, the command, the switch.
const CONT: [Col; 3] = [Col::W(300.), Col::Grow, Col::W(170.)];

/// The ages of the bulk Remove: days not used, or the project gone.
const AGES: [&str; 4] = ["30", "60", "90", "gone"];

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// One project or fleet Skipper with a setup, as `skipper::skipper_rows` gives it.
#[derive(Clone)]
struct Row {
    /// A project's name, or `fleet:<name>`.
    scope: String,
    /// `open`, `closed` or `gone`.
    project: String,
    /// `none`, `template` or `edited`.
    status: String,
    file: String,
    running: bool,
    open_work: bool,
    last_used: Option<u64>,
}

/// What the page keeps while Settings is open.
#[derive(Default)]
pub struct State {
    /// `[skiff_agent]` as read last. `None`: not read yet.
    set: Option<SkiffAgent>,
    /// The agents, for a client that has no list of its own.
    agents: Vec<AgentInfo>,
    /// Each instruction file and its status.
    files: Vec<FileStatus>,
    /// The Skippers with a setup. `None`: not read, or the read failed.
    rows: Option<Vec<Row>>,
    /// The first read is done.
    ready: bool,
    /// The Not running group shows its rows.
    open: bool,
    /// The line of the last Remove, and each refusal.
    line: Option<String>,
    errors: Vec<String>,
    /// One error line under a row, by its file.
    file_errors: HashMap<String, String>,
    /// The error of the last read or edit.
    error: Option<String>,
}

/// One read of the page's data.
struct Loaded {
    main: String,
    word: String,
    agents: Vec<AgentInfo>,
    files: Vec<FileStatus>,
    rows: Option<Vec<Row>>,
    set: SkiffAgent,
}

/// One edit of `[skiff_agent]`.
enum Edit {
    Name(Option<String>),
    Word(Option<String>),
    Agent(Option<String>),
    Model(Option<String>),
    Continue(bool),
    ProjectAgent(Option<String>),
    ProjectModel(Option<String>),
    /// One Skipper's own agent and model, by scope. No agent: the row goes.
    Skipper(String, Option<String>, Option<String>),
}

/// What every Skipper row needs to draw.
struct Draw<'a> {
    set: &'a SkiffAgent,
    agents: &'a [AgentInfo],
    /// The agents to pick from: the enabled ones and the person's own.
    choices: Vec<&'a AgentInfo>,
    /// The agent of the all row.
    shared: Option<&'a AgentInfo>,
    /// The person's word for a Skipper.
    word: String,
    /// The table has the Last used column.
    used: bool,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Reads the config, the instruction files and the Skippers with a setup.
fn read(sessions: Option<&[SessionInfo]>) -> Result<Loaded> {
    let cfg = config::load()?;
    let rows = skipper::skipper_rows(&cfg, sessions).ok().map(|list| {
        list.into_iter()
            .map(|r| Row {
                scope: r.scope,
                project: r.project,
                status: r.status,
                file: r.file,
                running: r.running,
                open_work: r.open_work,
                last_used: r.last_used,
            })
            .collect()
    });
    Ok(Loaded {
        main: skipper::name(&cfg),
        word: cfg.skiff_agent.skipper_word(),
        agents: skiff_core::project::agents(),
        // A refused folder has no files to show.
        files: skipper::instructions(&cfg).unwrap_or_default(),
        rows,
        set: cfg.skiff_agent,
    })
}

/// Writes one edit to the config.
fn apply(edit: &Edit) -> Result<()> {
    use SkiffAgentKey as K;
    match edit {
        Edit::Name(v) => config::set_skiff_agent(K::Name(v.as_deref())),
        Edit::Word(v) => config::set_skiff_agent(K::SkipperName(v.as_deref())),
        Edit::Agent(v) => config::set_skiff_agent(K::Agent(v.as_deref())),
        Edit::Model(v) => config::set_skiff_agent(K::Model(v.as_deref())),
        Edit::Continue(on) => config::set_skiff_agent(K::ContinueOnRestore(*on)),
        Edit::ProjectAgent(v) => config::set_skiff_agent(K::ProjectAgent(v.as_deref())),
        Edit::ProjectModel(v) => config::set_skiff_agent(K::ProjectModel(v.as_deref())),
        Edit::Skipper(scope, agent, model) => {
            config::set_skipper_agent(scope, agent.as_deref(), model.as_deref())
        }
    }
}

/// A stored word without its outer spaces. Empty is none.
fn word_of(v: &Option<String>) -> Option<String> {
    v.as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// The new value when it is not the stored one.
fn changed(now: Option<String>, was: &Option<String>) -> Option<Option<String>> {
    (now != word_of(was)).then_some(now)
}

/// An agent in a picker: a custom agent says so.
fn label(a: &AgentInfo) -> String {
    if a.custom {
        format!("{} (custom)", a.id)
    } else {
        a.id.clone()
    }
}

/// The agents to pick from, after `first` (value "") when given.
fn entries(choices: &[&AgentInfo], first: Option<String>) -> Vec<(String, String)> {
    first
        .map(|f| (String::new(), f))
        .into_iter()
        .chain(choices.iter().map(|a| (a.id.clone(), label(a))))
        .collect()
}

/// `modelFlag`: the agent takes a model flag. A custom agent takes its model in its command.
fn has_model_flag(a: Option<&AgentInfo>) -> bool {
    a.is_some_and(|a| !a.custom && tasks::model_flag(&a.id).is_some())
}

/// `scopeName`: the fleet's or the project's name.
fn scope_name(scope: &str) -> &str {
    scope.strip_prefix("fleet:").unwrap_or(scope)
}

/// `skipperLabel`: "skiff Skipper", "harbor fleet Skipper".
fn skipper_label(scope: &str, word: &str) -> String {
    match scope.strip_prefix("fleet:") {
        Some(fleet) => format!("{fleet} fleet {word}"),
        None => format!("{scope} {word}"),
    }
}

/// The row scope of an instruction file. `None`: the Admiral's.
fn scope_key(scope: &Scope) -> Option<String> {
    match scope {
        Scope::Skipper => None,
        Scope::Fleet(n) => Some(format!("fleet:{n}")),
        Scope::Project(n) => Some(n.clone()),
    }
}

/// The file scope that `Scope::arg` names.
fn scope_from(arg: &str) -> Scope {
    match arg.split_once(':') {
        Some(("fleet", n)) => Scope::Fleet(n.to_owned()),
        Some(("project", n)) => Scope::Project(n.to_owned()),
        _ => Scope::Skipper,
    }
}

/// `fileOf`: the instruction file of a row.
fn file_of<'a>(files: &'a [FileStatus], scope: Option<&str>) -> Option<&'a FileStatus> {
    files
        .iter()
        .find(|f| scope_key(&f.scope).as_deref() == scope)
}

/// `fileOfRow`: the file of a row the files list does not have: a closed or gone project's.
fn row_file(r: &Row) -> FileStatus {
    FileStatus {
        scope: match r.scope.strip_prefix("fleet:") {
            Some(fleet) => Scope::Fleet(fleet.to_owned()),
            None => Scope::Project(r.scope.clone()),
        },
        file: r.file.clone(),
        path: PathBuf::new(),
        status: match r.status.as_str() {
            "none" => Status::None,
            "template" => Status::Template,
            "edited" => Status::Edited,
            _ => Status::EditedTemplateChanged,
        },
        modified: None,
        size: None,
    }
}

/// The Skippers of a page with no rows read: each file's, else each face's.
fn fallback(state: &State, avatars: &HashMap<String, (u32, Option<String>)>) -> Vec<String> {
    if !state.ready || state.rows.is_some() {
        return Vec::new();
    }
    let mut list: Vec<String> = state
        .files
        .iter()
        .filter_map(|f| scope_key(&f.scope))
        .collect();
    if list.is_empty() {
        list = avatars.keys().filter(|s| !s.is_empty()).cloned().collect();
        list.sort();
    }
    list
}

/// `removable`: the Skipper does not run and has no open work.
fn removable(r: &Row) -> bool {
    !r.running && !r.open_work
}

/// `bulkPick`: the Skippers the bulk Remove takes at `age`.
fn goes<'a>(rows: &'a [Row], age: &str, now: u64) -> Vec<&'a Row> {
    let days: u64 = age.parse().unwrap_or(0);
    rows.iter()
        .filter(|r| removable(r))
        .filter(|r| {
            if age == "gone" {
                r.project == "gone"
            } else {
                days > 0
                    && r.last_used
                        .is_some_and(|u| u > 0 && now.saturating_sub(u) >= days * DAY)
            }
        })
        .collect()
}

fn age_label(age: &str) -> String {
    if age == "gone" {
        "Project gone".to_owned()
    } else {
        format!("Not used {age}+ days")
    }
}

/// "1 Skipper", "3 Skippers".
fn count_words(n: usize) -> String {
    format!("{n} Skipper{}", if n == 1 { "" } else { "s" })
}

/// `lastUsed`: "Yesterday", "15 days ago", "5 weeks ago", "3 months ago".
fn last_used(ms: Option<u64>, now: u64) -> String {
    let Some(ms) = ms.filter(|m| *m > 0) else {
        return "—".to_owned();
    };
    let ago = |n: u64, unit: &str| format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" });
    let d = now.saturating_sub(ms) / DAY;
    match d {
        0 => "Today".to_owned(),
        1 => "Yesterday".to_owned(),
        d if d < 30 => ago(d, "day"),
        d if d < 60 => ago((d as f64 / 7.).round() as u64, "week"),
        d => ago((d as f64 / 30.).round() as u64, "month"),
    }
}

/// `fullDate`: "Nov 17, 2026", in this computer's time zone.
fn full_date(ms: u64) -> String {
    let secs = (ms / 1000) as libc::time_t;
    // SAFETY: `tm` is plain data, and both pointers are valid for the call.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&secs, &mut tm).is_null() {
            return String::new();
        }
        tm
    };
    format!(
        "{} {}, {}",
        MONTHS[tm.tm_mon.rem_euclid(12) as usize],
        tm.tm_mday,
        tm.tm_year + 1900
    )
}

/// `fileSize`: "640 B", "3.4 KB".
fn file_size(n: u64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else {
        format!("{:.1} KB", n as f64 / 1024.)
    }
}

/// `refusal`: the words of a Remove that was refused.
fn refusal(scope: &str, why: &str) -> String {
    let name = scope_name(scope);
    match why {
        skipper::RUNNING => format!("{name}: the Skipper runs. Its setup stays."),
        skipper::OPEN_WORK => format!("{name}: the Skipper has open tasks. Its setup stays."),
        skipper::NO_SESSIONS => {
            format!("{name}: Skiff cannot read the sessions. The setup stays.")
        }
        skipper::NO_LEDGER => format!("{name}: Skiff cannot read the Ledger. The setup stays."),
        _ => format!("{name}: {why}"),
    }
}

impl Workspace {
    fn skp(&self) -> Option<&State> {
        self.settings.as_ref().map(|s| &s.skippers)
    }

    fn skp_mut(&mut self) -> Option<&mut State> {
        self.settings.as_mut().map(|s| &mut s.skippers)
    }

    /// The agents: the daemon's list, else the page's own read.
    fn skp_agents(&self) -> &[AgentInfo] {
        match (&self.agents, self.skp()) {
            (Some(list), _) => list,
            (None, Some(state)) => &state.agents,
            (None, None) => &[],
        }
    }

    /// The agent of the all row: its own when it is on, else the Admiral's.
    fn skp_shared(&self, set: &SkiffAgent) -> Option<&AgentInfo> {
        let agents = self.skp_agents();
        agents
            .iter()
            .filter(|a| a.enabled || a.custom)
            .find(|a| Some(a.id.as_str()) == set.project_agent.as_deref())
            .or_else(|| skipper::choose(agents, set.agent.as_deref()))
    }

    /// The page reads its data. `shown`: it is the page on screen.
    pub fn open_skippers(&mut self, shown: bool, cx: &mut Context<Self>) {
        if shown {
            self.skp_fields();
        }
        self.skp_load(cx);
    }

    /// Reads the config, the files and the rows again, off the window's thread.
    fn skp_load(&mut self, cx: &mut Context<Self>) {
        let (client, rt) = (self.connection.client.clone(), self.rt.clone());
        self.bg(
            cx,
            move || {
                // Without the sessions no row runs.
                let sessions = rt.block_on(client.list_sessions()).ok();
                read(sessions.as_deref()).map_err(|e| format!("{e:#}"))
            },
            |this, out, _| {
                match out {
                    Ok(loaded) => {
                        this.main_name = loaded.main;
                        this.skipper_word = loaded.word;
                        this.agent_pick = loaded.set.agent.clone();
                        if let Some(state) = this.skp_mut() {
                            state.set = Some(loaded.set);
                            state.agents = loaded.agents;
                            state.files = loaded.files;
                            state.rows = loaded.rows;
                            state.ready = true;
                        }
                    }
                    Err(e) => {
                        if let Some(state) = this.skp_mut() {
                            state.error = Some(e);
                            state.ready = true;
                        }
                    }
                }
                this.skp_fields();
            },
        );
    }

    /// The name and model fields, from what the config holds.
    fn skp_fields(&mut self) {
        let Some(state) = self.skp() else { return };
        let Some(set) = &state.set else { return };
        let mut fields = vec![
            ("name".to_owned(), set.name.clone().unwrap_or_default()),
            ("model".to_owned(), set.model.clone().unwrap_or_default()),
            (
                "word".to_owned(),
                set.skipper_name.clone().unwrap_or_default(),
            ),
            (
                "pmodel".to_owned(),
                set.project_model.clone().unwrap_or_default(),
            ),
        ];
        let scopes: Vec<String> = match &state.rows {
            Some(rows) => rows.iter().map(|r| r.scope.clone()).collect(),
            None => fallback(state, &self.avatars),
        };
        for scope in scopes {
            let model = set.skippers.get(&scope).and_then(|r| r.model.clone());
            fields.push((format!("m.{scope}"), model.unwrap_or_default()));
        }
        for (key, text) in fields {
            self.input_set(&format!("{KEY}{key}"), &text, false);
        }
    }

    /// Saves one edit, then reads the page again.
    fn skp_save(&mut self, edit: Edit, cx: &mut Context<Self>) {
        if self.live() {
            return self.skp_fields();
        }
        if let Some(state) = self.skp_mut() {
            state.error = None;
        }
        self.bg(
            cx,
            move || apply(&edit).map_err(|e| format!("{e:#}")),
            |this, out, cx| {
                if let Err(e) = out
                    && let Some(state) = this.skp_mut()
                {
                    state.error = Some(e);
                }
                this.skp_load(cx);
            },
        );
    }

    /// A name or a model field gave up the keys.
    pub fn commit_skippers(&mut self, key: &str, text: &str, cx: &mut Context<Self>) {
        let Some(set) = self.skp().and_then(|s| s.set.clone()) else {
            return;
        };
        let Some(what) = key.strip_prefix(KEY) else {
            return;
        };
        let v = text.trim();
        let now = (!v.is_empty()).then(|| v.to_owned());
        let is_model = !matches!(what, "name" | "word");
        let edit = if is_model && v.chars().any(char::is_whitespace) {
            if let Some(state) = self.skp_mut() {
                state.error = Some("A model is one word, as in opus.".to_owned());
            }
            None
        } else {
            match what {
                "name" => changed(now, &set.name).map(Edit::Name),
                "word" => changed(now, &set.skipper_name).map(Edit::Word),
                "model" => changed(now, &set.model).map(Edit::Model),
                "pmodel" => changed(now, &set.project_model).map(Edit::ProjectModel),
                _ => match what.strip_prefix("m.") {
                    Some(scope) => match set.skippers.get(scope) {
                        Some(own) => changed(now, &own.model).map(|model| {
                            Edit::Skipper(scope.to_owned(), Some(own.agent.clone()), model)
                        }),
                        // A model typed in a row with no agent of its own makes one with the all row's agent.
                        None => {
                            let shared = self.skp_shared(&set).map(|a| a.id.clone());
                            now.zip(shared).map(|(model, agent)| {
                                Edit::Skipper(scope.to_owned(), Some(agent), Some(model))
                            })
                        }
                    },
                    None => None,
                },
            }
        };
        match edit {
            Some(edit) => self.skp_save(edit, cx),
            None => self.skp_fields(),
        }
    }

    /// A pick in a picker, in the Add Skipper… menu, or the action of a dialog.
    pub fn pick_skippers(&mut self, key: &str, value: &str, cx: &mut Context<Self>) {
        let Some(what) = key.strip_prefix(KEY) else {
            return;
        };
        let some = (!value.is_empty()).then(|| value.to_owned());
        match what {
            "agent" => self.skp_save(Edit::Agent(some), cx),
            "pagent" => self.skp_save(Edit::ProjectAgent(some), cx),
            "add" => self.skp_add(value.to_owned(), cx),
            "reset" => self.skp_reset(scope_from(value), cx),
            "remove" => self.skp_remove(vec![value.to_owned()], cx),
            "age" => self.skp_ask_many(value),
            "many" => {
                // The count is made again at the Remove.
                let rows = self.skp().and_then(|s| s.rows.clone()).unwrap_or_default();
                let scopes: Vec<String> = goes(&rows, value, now_ms())
                    .into_iter()
                    .map(|r| r.scope.clone())
                    .collect();
                if !scopes.is_empty() {
                    self.skp_remove(scopes, cx);
                }
            }
            _ => {
                // A new agent starts with its default model.
                if let Some(scope) = what.strip_prefix("a.") {
                    self.skp_save(Edit::Skipper(scope.to_owned(), some, None), cx);
                }
            }
        }
    }

    /// Add Skipper…: the Skipper gets its own agent row.
    fn skp_add(&mut self, scope: String, cx: &mut Context<Self>) {
        if self.live() {
            return;
        }
        self.bg(
            cx,
            move || {
                config::load()
                    .and_then(|cfg| skipper::add_skipper(&cfg, &scope))
                    .map_err(|e| format!("{e:#}"))
            },
            |this, out, cx| {
                if let Some(state) = this.skp_mut() {
                    state.line = None;
                    match out {
                        Ok(()) => {
                            state.open = true;
                            state.errors.clear();
                        }
                        Err(e) => state.errors = vec![e],
                    }
                }
                this.skp_load(cx);
            },
        );
    }

    /// Edit: the file opens as Open with › Text files says. A missing file is
    /// written from the template first.
    fn skp_edit(&mut self, scope: Scope, cx: &mut Context<Self>) {
        if self.live() {
            return;
        }
        let file = scope.file();
        if let Some(state) = self.skp_mut() {
            state.file_errors.remove(&file);
        }
        self.bg(
            cx,
            move || -> Result<bool, String> {
                let cfg = config::load().map_err(|e| format!("{e:#}"))?;
                let path = skipper::edit_file(&cfg, &scope).map_err(|e| format!("{e:#}"))?;
                let cwd = path
                    .parent()
                    .map_or_else(|| PathBuf::from("/"), PathBuf::from);
                match open::plan_text(&path, &cfg.open) {
                    Plan::Run(script) if !open::previews_text(&cfg.open) => {
                        open::start(&script, &cwd)
                            .map(|_| true)
                            .map_err(|e| format!("{e:#}"))
                    }
                    // False: no app opens the file.
                    _ => Ok(open::open_default(&path).is_ok()),
                }
            },
            move |this, out, cx| {
                let why = match out {
                    Ok(true) => None,
                    Ok(false) => Some(format!("No app opens {file}.")),
                    Err(e) => Some(e),
                };
                if let Some(why) = why
                    && let Some(state) = this.skp_mut()
                {
                    state.file_errors.insert(file, why);
                }
                this.skp_load(cx);
            },
        );
    }

    /// Reset…: asks, with the file's date and size.
    fn skp_ask_reset(&mut self, f: &FileStatus) {
        if self.live() {
            return;
        }
        let base = f.file.rsplit('/').next().unwrap_or(&f.file);
        let who = match &f.scope {
            Scope::Skipper => "Every Skipper reads".to_owned(),
            Scope::Fleet(name) | Scope::Project(name) => format!("The {name} Skipper reads"),
        };
        self.confirm = Some(Confirm {
            title: format!("Reset {} to the template?", f.file),
            body: format!(
                "Edited {} · {}. The file goes to {base}.bak. {who} it at its next start.",
                f.modified.map(full_date).unwrap_or_default(),
                file_size(f.size.unwrap_or(0)),
            ),
            action: "Reset".to_owned(),
            act: Act::Pick(format!("{KEY}reset"), f.scope.arg()),
        });
    }

    /// The template again. The old file goes to `<name>.bak`.
    fn skp_reset(&mut self, scope: Scope, cx: &mut Context<Self>) {
        if self.live() {
            return;
        }
        let file = scope.file();
        if let Some(state) = self.skp_mut() {
            state.file_errors.remove(&file);
        }
        self.bg(
            cx,
            move || {
                config::load()
                    .and_then(|cfg| skipper::reset_file(&cfg, &scope))
                    .map(|_| ())
                    .map_err(|e| format!("{e:#}"))
            },
            move |this, out, cx| {
                if let Err(e) = out
                    && let Some(state) = this.skp_mut()
                {
                    state.file_errors.insert(file, e);
                }
                this.skp_load(cx);
            },
        );
    }

    /// Remove… on one row: the dialog names the Skipper and what goes.
    fn skp_ask_remove(&mut self, scope: &str, edited: bool, word: &str) {
        if self.live() {
            return;
        }
        let mut body = "Removes its face, agent, model and instructions.".to_owned();
        if edited {
            body.push_str(" The instructions have edits: they are lost.");
        }
        self.confirm = Some(Confirm {
            title: format!("Remove the setup of {}", skipper_label(scope, word)),
            body,
            action: "Remove".to_owned(),
            act: Act::Pick(format!("{KEY}remove"), scope.to_owned()),
        });
    }

    /// Remove… on the band: the ages to pick from, each with its count.
    fn skp_remove_menu(&mut self, at: Point<Pixels>) {
        if self.live() {
            return;
        }
        let rows = self.skp().and_then(|s| s.rows.clone()).unwrap_or_default();
        let now = now_ms();
        let counts: Vec<usize> = AGES.iter().map(|age| goes(&rows, age, now).len()).collect();
        let entries = AGES
            .iter()
            .zip(&counts)
            .map(|(age, n)| {
                Entry::Item(Item {
                    icon: None,
                    glyph: false,
                    flip: false,
                    label: age_label(age),
                    hint: count_words(*n),
                    key: None,
                    danger: false,
                    disabled: *n == 0,
                    act: Act::Pick(format!("{KEY}age"), (*age).to_owned()),
                })
            })
            .collect();
        self.ctx = Some(CtxMenu {
            title: "Remove: Skippers".to_owned(),
            entries,
            at,
            lit: counts.iter().position(|n| *n > 0).unwrap_or(0),
            pc: self.project_color(None),
            ..Default::default()
        });
    }

    /// The dialog of the bulk Remove at `age`: each Skipper that goes, and what goes.
    fn skp_ask_many(&mut self, age: &str) {
        if self.live() {
            return;
        }
        let Some(state) = self.skp() else { return };
        let word = state
            .set
            .as_ref()
            .and_then(|s| word_of(&s.skipper_name))
            .unwrap_or_else(|| "Skipper".to_owned());
        let rows = state.rows.clone().unwrap_or_default();
        let list = goes(&rows, age, now_ms());
        if list.is_empty() {
            return;
        }
        let edited = list.iter().filter(|r| r.status == "edited").count();
        let mut says = "Removes the face, agent, model and instructions of each.".to_owned();
        if edited > 0 {
            says.push_str(&format!(
                " {edited} {} edited instructions: the edits are lost.",
                if edited == 1 { "has" } else { "have" }
            ));
        }
        // A long list does not fit the dialog: the menu gave its count.
        let mut lines: Vec<String> = if list.len() <= 12 {
            list.iter()
                .map(|r| skipper_label(&r.scope, &word))
                .collect()
        } else {
            Vec::new()
        };
        lines.push(says);
        self.confirm = Some(Confirm {
            title: "Remove Skipper setups".to_owned(),
            body: lines.join("\n"),
            action: "Remove".to_owned(),
            act: Act::Pick(format!("{KEY}many"), age.to_owned()),
        });
    }

    /// Remove: the setups of `scopes`. The line says how many went, and each
    /// refusal has its own line.
    fn skp_remove(&mut self, scopes: Vec<String>, cx: &mut Context<Self>) {
        if self.live() {
            return;
        }
        if let Some(state) = self.skp_mut() {
            state.errors.clear();
            state.line = None;
        }
        let (client, rt) = (self.connection.client.clone(), self.rt.clone());
        self.bg(
            cx,
            move || -> Result<Vec<(String, Option<String>)>, String> {
                let cfg = config::load().map_err(|e| format!("{e:#}"))?;
                // The sessions are read again under the folder lock.
                let live = || rt.block_on(client.list_sessions()).ok();
                let out =
                    skipper::remove_skippers(&cfg, &scopes, live).map_err(|e| format!("{e:#}"))?;
                Ok(out.into_iter().map(|r| (r.scope, r.error)).collect())
            },
            |this, out, cx| {
                if let Some(state) = this.skp_mut() {
                    match out {
                        Ok(list) => {
                            let done = list.iter().filter(|(_, e)| e.is_none()).count();
                            state.line =
                                Some(format!("Removed the setup of {}.", count_words(done)));
                            state.errors = list
                                .iter()
                                .filter_map(|(scope, e)| Some(refusal(scope, e.as_deref()?)))
                                .collect();
                        }
                        Err(e) => state.errors = vec![e],
                    }
                }
                this.skp_load(cx);
            },
        );
    }

    /// Add Skipper…: a menu of the open projects and fleets whose Skipper has no row.
    fn skp_add_menu(&mut self, free: &[String], at: Point<Pixels>) {
        let entries = free
            .iter()
            .map(|scope| {
                Entry::Item(Item {
                    icon: None,
                    glyph: false,
                    flip: false,
                    label: skipper_label(scope, "Skipper"),
                    hint: String::new(),
                    key: None,
                    danger: false,
                    disabled: false,
                    act: Act::Pick(format!("{KEY}add"), scope.clone()),
                })
            })
            .collect();
        self.ctx = Some(CtxMenu {
            title: "Add Skipper…".to_owned(),
            entries,
            at,
            lit: 0,
            pc: self.project_color(None),
            ..Default::default()
        });
    }

    /// The count on the page's tab: the Admiral and each Skipper with a setup.
    pub fn count_skippers(&self) -> String {
        let Some(state) = self.skp() else {
            return String::new();
        };
        match &state.rows {
            Some(rows) => (1 + rows.len()).to_string(),
            None if !state.files.is_empty() => state.files.len().to_string(),
            None => String::new(),
        }
    }

    /// One row of the table. Six cells; a table without Last used drops the fourth.
    fn skp_line(&self, used: bool, mut cells: Vec<AnyElement>) -> Div {
        if used {
            self.set_row(&COLS, cells)
        } else {
            cells.remove(3);
            self.set_row(&OLD, cells)
        }
    }

    /// `.c-who`: the face or the kind, then the name.
    fn skp_who(&self, lead: AnyElement, rest: AnyElement) -> AnyElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(12.))
            .child(lead)
            .child(rest)
            .into_any_element()
    }

    /// A name field beside a face: words until it has the keys. `hint`: the default name.
    fn skp_name(
        &self,
        key: &str,
        hint: &str,
        value: &str,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        if self.live() {
            return div()
                .flex_1()
                .min_w_0()
                .px(px(4.))
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .when(value.is_empty(), |d| d.text_color(rgb(t.text_dim)))
                .child(if value.is_empty() { hint } else { value }.to_owned())
                .into_any_element();
        }
        let look = Look {
            mono: false,
            size: 13.,
            medium: true,
        };
        let focused = self.input_focused(key);
        div()
            .flex_1()
            .min_w_0()
            .h(px(32.))
            .flex()
            .items_center()
            .px(px(4.))
            .rounded(px(6.))
            .when(focused, |d| {
                d.bg(rgba_of(t.text, 0.06))
                    .border_1()
                    .border_color(rgb(t.text_3))
                    .px(px(3.))
            })
            .relative()
            .child(self.stop(key, Kind::Field, 0., 6., cx))
            .child(self.input_el(key, look, t.text, hint, window, cx))
            .into_any_element()
    }

    /// `modelCell`: one word in a field. Empty is the agent's default. An agent
    /// with no model flag shows "in the command" in place of the field.
    fn skp_model(
        &self,
        key: &str,
        agent: Option<&AgentInfo>,
        value: Option<&str>,
        hint: &str,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        if !has_model_flag(agent) {
            return div()
                .px(px(12.))
                .truncate()
                .text_color(rgb(t.text_3))
                .child(if agent.is_some() {
                    "in the command"
                } else {
                    ""
                })
                .into_any_element();
        }
        if self.live() {
            return match value.filter(|v| !v.is_empty()) {
                Some(v) => self.cell_mono(v),
                None => div()
                    .px(px(12.))
                    .truncate()
                    .font_family("JetBrains Mono")
                    .text_color(rgb(t.text_dim))
                    .child(hint.to_owned())
                    .into_any_element(),
            };
        }
        self.set_field(key, hint, true, window, cx)
    }

    /// `.c-used`: a Last used cell.
    fn skp_used(&self, text: &str, dim: bool) -> AnyElement {
        let t = self.tokens;
        div()
            .px(px(12.))
            .truncate()
            .text_size(px(12.))
            .text_color(rgb(if dim { t.text_3 } else { t.text_2 }))
            .child(text.to_owned())
            .into_any_element()
    }

    /// `fileCell`: the Instructions cell, a square and the file's state.
    fn skp_file(&self, f: Option<&FileStatus>) -> AnyElement {
        let t = self.tokens;
        let Some(f) = f else {
            return self.cell_none();
        };
        let (words, square) = match f.status {
            Status::None => ("none", t.rule_strong),
            Status::Template => ("template", t.text_dim),
            Status::Edited | Status::EditedTemplateChanged => ("edited", t.ok),
        };
        div()
            .px(px(12.))
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(12.))
            .whitespace_nowrap()
            .when(f.status == Status::None, |d| d.text_color(rgb(t.text_dim)))
            .child(div().size(px(8.)).flex_none().bg(rgb(square)))
            .child(words)
            .when(f.status == Status::EditedTemplateChanged, |d| {
                d.child(
                    div()
                        .text_color(rgb(t.text_dim))
                        .child("· template changed"),
                )
            })
            .into_any_element()
    }

    /// `fileActs`: Edit and Reset… of one file, then what the row adds.
    /// Reset… shows on an edited file only.
    fn skp_acts(
        &self,
        f: Option<&FileStatus>,
        editable: bool,
        end: Option<AnyElement>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let mut acts: Vec<AnyElement> = Vec::new();
        if let Some(f) = f.filter(|_| editable) {
            let scope = f.scope.clone();
            acts.push(
                self.set_btn(
                    format!("sk-edit:{}", f.file),
                    "Edit",
                    Btn::Std,
                    Some(Self::press(cx, move |this, _, _, cx| {
                        this.skp_edit(scope.clone(), cx);
                        cx.notify();
                    })),
                    cx,
                )
                .into_any_element(),
            );
            if matches!(f.status, Status::Edited | Status::EditedTemplateChanged) {
                let file = f.clone();
                acts.push(
                    self.set_btn(
                        format!("sk-reset:{}", f.file),
                        "Reset…",
                        Btn::Std,
                        Some(Self::press(cx, move |this, _, _, cx| {
                            this.skp_ask_reset(&file);
                            cx.notify();
                        })),
                        cx,
                    )
                    .into_any_element(),
                );
            }
        }
        acts.extend(end);
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(8.))
            .px(px(12.))
            .children(acts)
            .into_any_element()
    }

    /// One error row under the row of each file with a fault.
    fn skp_file_errors(&self, f: Option<&FileStatus>) -> Option<AnyElement> {
        let why = self.skp()?.file_errors.get(&f?.file)?;
        Some(self.set_error(why))
    }

    /// One Skipper's row: its face and name, agent, model, last use,
    /// instructions and actions. With a row of its own, the agent and model
    /// show bright. With none, both show the all row's choice dim.
    #[allow(clippy::too_many_arguments)]
    fn skp_row(
        &self,
        d: &Draw,
        scope: &str,
        f: Option<&FileStatus>,
        used: (String, bool),
        editable: bool,
        mark: Option<&str>,
        end: Option<AnyElement>,
        window: &Window,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let t = self.tokens;
        let live = self.live();
        let who = div()
            .size_full()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(12.))
            .child(self.face(Some(scope), 28.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .when(mark.is_some(), |n| n.text_color(rgb(t.text_2)))
                    .child(skipper_label(scope, &d.word)),
            )
            .child(div().flex_1())
            // The mark of a gone or closed project.
            .when_some(mark, |w, words| {
                w.child(
                    div()
                        .flex_none()
                        .text_size(px(11.))
                        .text_color(rgb(t.text_3))
                        .child(words.to_owned()),
                )
            })
            .into_any_element();
        let own = d.set.skippers.get(scope);
        let own_agent = own.and_then(|o| d.choices.iter().copied().find(|a| a.id == o.agent));
        // An agent that is off or gone still shows, so the picker shows the truth.
        let shows = match (own, own_agent) {
            (None, _) => d.shared.map(|a| a.id.clone()).unwrap_or_default(),
            (Some(_), Some(a)) => label(a),
            (Some(o), None) if d.agents.iter().any(|a| a.id == o.agent) => {
                format!("{} (off)", o.agent)
            }
            (Some(o), None) => format!("{} (gone)", o.agent),
        };
        let options = if live || d.choices.is_empty() {
            Vec::new()
        } else {
            entries(&d.choices, Some("Same as all".to_owned()))
        };
        let agent = self.set_picker(
            &format!("{KEY}a.{scope}"),
            &format!("{}'s agent", skipper_label(scope, &d.word)),
            &shows,
            own.is_none(),
            options,
            own.map_or("", |o| o.agent.as_str()),
            cx,
        );
        let key = format!("{KEY}m.{scope}");
        let model = match own {
            Some(o) => self.skp_model(
                &key,
                own_agent,
                o.model.as_deref(),
                "agent's default",
                window,
                cx,
            ),
            None => self.skp_model(
                &key,
                d.shared,
                None,
                d.set.project_model.as_deref().unwrap_or("agent's default"),
                window,
                cx,
            ),
        };
        let mut out = vec![
            self.skp_line(
                d.used,
                vec![
                    who,
                    agent,
                    model,
                    self.skp_used(&used.0, used.1),
                    self.skp_file(f),
                    self.skp_acts(f, editable, end, cx),
                ],
            )
            .into_any_element(),
        ];
        out.extend(self.skp_file_errors(f));
        out
    }

    /// `.sk-fold`: the Not running band. A press folds or shows its rows.
    fn skp_fold(&self, count: usize, open: bool, remove: bool, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let toggle = |this: &mut Self| {
            if let Some(state) = this.skp_mut() {
                state.open = !state.open;
            }
        };
        div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .bg(rgb(t.head))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                self.stop_btn(
                    "sk-fold",
                    Some(Self::press(cx, move |this, _, _, cx| {
                        toggle(this);
                        cx.notify();
                    })),
                    (0., 0.),
                    cx,
                )
                .flex_1()
                .min_w_0()
                .h_full()
                .justify_start()
                .gap(px(8.))
                .px(px(12.))
                .hover(|s| s.bg(rgb(mix(t.head, t.text, 0.04))))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(t.text_3))
                        .child("Not running"),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(rgb(t.text_3))
                        .child(count.to_string()),
                ),
            )
            .when(remove, |band| {
                band.child(div().mx(px(12.)).flex_none().child(self.set_btn(
                    "sk-remove-many",
                    "Remove…",
                    Btn::Danger,
                    Some(Self::press(cx, |this, e: &ClickEvent, _, cx| {
                        this.skp_remove_menu(e.position());
                        cx.notify();
                    })),
                    cx,
                )))
            })
            .child(
                self.stop_btn(
                    "sk-chev",
                    Some(Self::press(cx, move |this, _, _, cx| {
                        toggle(this);
                        cx.notify();
                    })),
                    (0., 6.),
                    cx,
                )
                .accessibility_label("Not running")
                .h_full()
                .flex_none()
                .px(px(12.))
                .child(
                    svg()
                        .path(icons::path("chevron"))
                        .size(px(12.))
                        .flex_none()
                        .text_color(rgb(t.text_3))
                        .when(!open, |s| {
                            s.with_transformation(Transformation::rotate(gpui::radians(
                                -std::f32::consts::FRAC_PI_2,
                            )))
                        }),
                ),
            )
            .into_any_element()
    }

    /// `.set-hint`: the line of the last Remove, with the mark of a change.
    fn skp_hint(&self, line: &str) -> AnyElement {
        let t = self.tokens;
        div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .border_b_1()
            .border_color(rgb(t.rule))
            .text_size(px(12.))
            .text_color(rgb(t.text_3))
            .child(div().size(px(8.)).flex_none().bg(rgb(t.ok)))
            .child(line.to_owned())
            .into_any_element()
    }

    /// The page: its head, the column heads, then one row for each Skipper.
    pub fn page_skippers(&self, window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = self.tokens;
        let mut out = vec![self.set_head("Skippers", Vec::new(), cx)];
        let Some(state) = self.skp() else {
            return out;
        };
        let Some(set) = state.set.as_ref() else {
            if let Some(e) = &state.error {
                out.push(self.set_error(e));
            }
            return out;
        };
        let live = self.live();
        let agents = self.skp_agents();
        // Enabled agents and the person's own.
        let choices: Vec<&AgentInfo> = agents.iter().filter(|a| a.enabled || a.custom).collect();
        let chosen = skipper::choose(agents, set.agent.as_deref());
        let main = word_of(&set.name).unwrap_or_else(|| skipper::DEFAULT_NAME.to_owned());
        let list = state.rows.as_deref();
        let pending = !state.ready;
        let used = list.is_some() || pending;
        let now = now_ms();

        out.push(if used {
            self.set_cols(&[
                (COLS[0], "Skipper"),
                (COLS[1], "Agent"),
                (COLS[2], "Model"),
                (COLS[3], "Last used"),
                (COLS[4], "Instructions"),
                (COLS[5], ""),
            ])
        } else {
            self.set_cols(&[
                (OLD[0], "Skipper"),
                (OLD[1], "Agent"),
                (OLD[2], "Model"),
                (OLD[3], "Instructions"),
                (OLD[4], ""),
            ])
        });

        // The Admiral.
        let admin_file = file_of(&state.files, None);
        let admiral_runs = self.admiral().is_some();
        out.push(
            self.skp_line(
                used,
                vec![
                    self.skp_who(
                        self.face(None, 28.),
                        self.skp_name(
                            &format!("{KEY}name"),
                            skipper::DEFAULT_NAME,
                            set.name.as_deref().unwrap_or_default(),
                            window,
                            cx,
                        ),
                    ),
                    self.set_picker(
                        &format!("{KEY}agent"),
                        &format!("{}'s agent", self.main_name),
                        &chosen.map_or_else(|| "No agent is on".to_owned(), label),
                        false,
                        if live {
                            Vec::new()
                        } else {
                            entries(&choices, None)
                        },
                        chosen.map_or("", |a| a.id.as_str()),
                        cx,
                    ),
                    self.skp_model(
                        &format!("{KEY}model"),
                        chosen,
                        set.model.as_deref(),
                        "agent's default",
                        window,
                        cx,
                    ),
                    self.skp_used(if admiral_runs { "Running" } else { "" }, false),
                    self.skp_file(admin_file),
                    self.skp_acts(admin_file, !live, None, cx),
                ],
            )
            .into_any_element(),
        );
        out.extend(self.skp_file_errors(admin_file));

        // Continue on restore: the Admiral's. The line it runs, and the switch. A custom agent has no line: off.
        let line = chosen.and_then(|a| skipper::continue_line(&a.id, &a.command));
        let on = line.is_some() && set.continue_on_restore;
        let can_switch = line.is_some() && !live;
        let words = match (&line, chosen) {
            (Some(line), _) => line.clone(),
            (None, Some(a)) => format!("{} has no continue command.", a.id),
            (None, None) => "No agent is on.".to_owned(),
        };
        out.push(
            self.set_row(
                &CONT,
                vec![
                    div()
                        .pl(px(50.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(rgb(t.text_2))
                        .child("Continue on restore")
                        .into_any_element(),
                    div()
                        .px(px(12.))
                        .truncate()
                        .font_family("JetBrains Mono")
                        .text_size(px(12.))
                        .text_color(rgb(t.text_3))
                        .child(words)
                        .into_any_element(),
                    self.set_switch(
                        "sk-continue",
                        on,
                        can_switch.then(|| -> Box<dyn Fn(&mut Self, bool, &mut Context<Self>)> {
                            Box::new(|this, next, cx| this.skp_save(Edit::Continue(next), cx))
                        }),
                        cx,
                    )
                    .justify_end()
                    .px(px(12.))
                    .into_any_element(),
                ],
            )
            .into_any_element(),
        );

        // The band, with Add Skipper… for the open projects and fleets whose Skipper has no row.
        let fallback = fallback(state, &self.avatars);
        let mut acts = Vec::new();
        if let Some(list) = list.filter(|_| !live) {
            let open: Vec<_> = self.projects.iter().filter(|p| p.error.is_none()).collect();
            let mut free: Vec<String> = Vec::new();
            for fleet in open.iter().filter_map(|p| p.fleet.as_deref()) {
                let scope = format!("fleet:{fleet}");
                if !free.contains(&scope) {
                    free.push(scope);
                }
            }
            free.extend(open.iter().map(|p| p.name.clone()));
            free.retain(|scope| !list.iter().any(|r| r.scope == *scope));
            if !free.is_empty() {
                acts.push(
                    self.set_btn(
                        "sk-add",
                        "Add Skipper…",
                        Btn::Std,
                        Some(Self::press(cx, move |this, e: &ClickEvent, _, cx| {
                            this.skp_add_menu(&free, e.position());
                            cx.notify();
                        })),
                        cx,
                    )
                    .into_any_element(),
                );
            }
        }
        let count = if pending {
            String::new()
        } else {
            list.map_or(fallback.len(), <[Row]>::len).to_string()
        };
        out.push(self.set_band("Project and fleet Skippers", &count, acts));

        // The row all project and fleet Skippers take their agent and model from.
        let own = choices
            .iter()
            .copied()
            .find(|a| Some(a.id.as_str()) == set.project_agent.as_deref());
        let shared = own.or(chosen);
        let same = format!("Same as {main}");
        out.push(
            self.skp_line(
                used,
                vec![
                    self.skp_who(
                        div()
                            .w(px(28.))
                            .flex_none()
                            .flex()
                            .justify_center()
                            .text_size(px(11.))
                            .text_color(rgb(t.text_3))
                            .child("all")
                            .into_any_element(),
                        self.skp_name(
                            &format!("{KEY}word"),
                            "Skipper",
                            set.skipper_name.as_deref().unwrap_or_default(),
                            window,
                            cx,
                        ),
                    ),
                    self.set_picker(
                        &format!("{KEY}pagent"),
                        "Project and fleet Skippers' agent",
                        &own.map_or_else(|| same.clone(), label),
                        false,
                        if live {
                            Vec::new()
                        } else {
                            entries(&choices, Some(same.clone()))
                        },
                        own.map_or("", |a| a.id.as_str()),
                        cx,
                    ),
                    self.skp_model(
                        &format!("{KEY}pmodel"),
                        shared,
                        set.project_model.as_deref(),
                        "agent's default",
                        window,
                        cx,
                    ),
                    self.cell_none(),
                    self.cell_none(),
                    self.cell_none(),
                ],
            )
            .into_any_element(),
        );

        let d = Draw {
            set,
            agents,
            choices,
            shared,
            word: word_of(&set.skipper_name).unwrap_or_else(|| "Skipper".to_owned()),
            used,
        };
        let mut errors_shown = false;
        match list {
            None => {
                if pending {
                    out.push(self.set_note("Loading…"));
                }
                for scope in &fallback {
                    out.extend(self.skp_row(
                        &d,
                        scope,
                        file_of(&state.files, Some(scope)),
                        (String::new(), false),
                        !live,
                        None,
                        None,
                        window,
                        cx,
                    ));
                }
            }
            Some(list) => {
                // The running Skippers in the order of the page.
                for r in list.iter().filter(|r| r.running) {
                    let f = file_of(&state.files, Some(&r.scope))
                        .cloned()
                        .unwrap_or_else(|| row_file(r));
                    out.extend(self.skp_row(
                        &d,
                        &r.scope,
                        Some(&f),
                        ("Running".to_owned(), false),
                        !live,
                        None,
                        None,
                        window,
                        cx,
                    ));
                }
                // Then one Not running group, folded at first, newest first.
                let mut idle: Vec<&Row> = list.iter().filter(|r| !r.running).collect();
                idle.sort_by(|a, b| b.last_used.unwrap_or(0).cmp(&a.last_used.unwrap_or(0)));
                if !idle.is_empty() {
                    let can_remove = !live && idle.iter().any(|r| removable(r));
                    out.push(self.skp_fold(idle.len(), state.open, state.open && can_remove, cx));
                }
                if state.open && !idle.is_empty() {
                    for r in idle {
                        let f = file_of(&state.files, Some(&r.scope))
                            .cloned()
                            .unwrap_or_else(|| row_file(r));
                        let mark = match r.project.as_str() {
                            "gone" => Some("Project removed"),
                            "closed" => Some("Project closed"),
                            _ => None,
                        };
                        // A Skipper with no file and no session yet never started: Never. One whose dates are not known: —.
                        let last = r.last_used.filter(|u| *u > 0);
                        let words = if last.is_none() && r.status == "none" {
                            "Never".to_owned()
                        } else {
                            last_used(last, now)
                        };
                        let old = last.is_some_and(|u| now.saturating_sub(u) > 60 * DAY);
                        let end = if removable(r) && !live {
                            let (scope, edited, word) =
                                (r.scope.clone(), r.status == "edited", d.word.clone());
                            self.stop_btn(
                                format!("sk-remove:{}", r.scope),
                                Some(Self::press(cx, move |this, _, _, cx| {
                                    this.skp_ask_remove(&scope, edited, &word);
                                    cx.notify();
                                })),
                                (0., 6.),
                                cx,
                            )
                            .accessibility_label("Remove")
                            .size(px(28.))
                            .flex_none()
                            .rounded(px(6.))
                            .bg(t.btn_fill())
                            .hover(|s| s.bg(rgba_of(t.text, 0.14)))
                            .child(
                                svg()
                                    .path(icons::path("tools-trash-2"))
                                    .size(px(14.))
                                    .flex_none()
                                    .text_color(rgb(t.text)),
                            )
                            .into_any_element()
                        } else {
                            div().w(px(26.)).flex_none().into_any_element()
                        };
                        // A gone project's file has no template: no Edit and no Reset….
                        out.extend(self.skp_row(
                            &d,
                            &r.scope,
                            Some(&f),
                            (words, old),
                            !live && r.project != "gone",
                            mark,
                            Some(end),
                            window,
                            cx,
                        ));
                    }
                    if let Some(line) = &state.line {
                        out.push(self.skp_hint(line));
                    }
                    out.extend(state.errors.iter().map(|e| self.set_error(e)));
                    errors_shown = true;
                }
            }
        }
        // A refusal shows also while the group is folded.
        if !errors_shown {
            out.extend(state.errors.iter().map(|e| self.set_error(e)));
        }
        if let Some(e) = &state.error {
            out.push(self.set_error(e));
        }
        out
    }
}
