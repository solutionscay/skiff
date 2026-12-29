//! Settings › Task types, as `taskTable` in `appearance/skiffAgentSettings.ts`
//! and `appearance/rowTable.ts` draw it: one row for each task type with its
//! name, agent, model and instruction file, and Add task type… in the head.
use std::path::PathBuf;

use gpui::{
    AnyElement, Context, IntoElement, ParentElement, Styled, Window, div, prelude::FluentBuilder,
    px, rgb,
};
use skiff_core::{config, open::Plan, project::AgentInfo, tasks::TaskType};

use super::{
    Tab,
    kit::{Btn, Col},
};
use crate::{
    Workspace,
    daemon::Command,
    ui::{Act, Confirm},
};

/// `.g-tasks`: type, agent, model, instructions, the row's buttons.
const COLS: [Col; 5] = [
    Col::W(300.),
    Col::W(190.),
    Col::W(190.),
    Col::Grow,
    Col::W(170.),
];

/// The field of a row's name, its model and its agent picker: the type's name follows.
const TYPE: &str = "set.tasks.type.";
const MODEL: &str = "set.tasks.model.";
const AGENT: &str = "set.tasks.agent.";
/// The name field of the row that Add task type… makes.
const NEW: &str = "set.tasks.new";

const BAD_NAME: &str = "Use lowercase letters, digits and -, as in code-review.";
const BAD_MODEL: &str = "A model is one word, as in opus.";

/// Keep the saved row with its preview. A preview can omit an invalid model.
type Row = (TaskType, config::TaskRow);

type Read = Result<(Vec<Row>, Option<String>), String>;

/// What the page keeps while Settings is open.
#[derive(Default)]
pub struct State {
    /// `[skiff_agent.tasks]` in file order. None until the first read ends.
    tasks: Option<Vec<Row>>,
    /// `[skiff_agent] agent`: a new task type starts with it.
    agent: Option<String>,
    /// The error of the last edit, under the table.
    error: Option<String>,
    /// Edit faults, by type: one line under the type's row.
    type_errors: Vec<(String, String)>,
    /// The row of a new task type shows.
    adding: bool,
}

/// One change of `[skiff_agent.tasks]`.
enum Edit {
    /// A new type and its agent.
    Add(String, String),
    /// A type with its agent and model.
    Set(String, String, Option<String>),
    /// A type and its new name.
    Rename(String, String),
    Remove(String, config::TaskRow),
}

fn fail(e: anyhow::Error) -> String {
    format!("{e:#}")
}

/// The task types as the config and the agent's folder have them now.
fn read() -> Read {
    let cfg = config::load().map_err(fail)?;
    let dir = skiff_client::skipper::configured(&cfg).map_err(fail)?;
    let rows =
        skiff_core::tasks::resolve(&cfg.skiff_agent.tasks, &skiff_core::project::agents(), &dir);
    let rows = rows
        .into_iter()
        .zip(cfg.skiff_agent.tasks.0.into_iter().map(|(_, row)| row))
        .collect();
    Ok((rows, cfg.skiff_agent.agent))
}

/// Writes one change, as `skiff_client::skipper::apply` does.
fn apply(edit: &Edit) -> anyhow::Result<()> {
    match edit {
        Edit::Add(name, agent) => config::add_task_type(name, agent, None),
        Edit::Set(name, agent, model) => config::set_task_type(name, agent, model.as_deref()),
        Edit::Rename(from, to) => {
            // The file moves first: a name a kept file has stops the rename.
            let dir = skiff_client::skipper::folder(&config::load()?)?;
            skiff_core::tasks::rename_file(&dir, from, to)?;
            config::rename_task_type(from, to).inspect_err(|_| {
                let _ = skiff_core::tasks::rename_file(&dir, to, from);
            })
        }
        Edit::Remove(name, expected) => {
            // edit_projects holds the file lock across the check and the nested edit.
            // Its revision covers projects only, so check the task row under the lock.
            let revision = config::projects_revision(&config::load()?.projects);
            config::edit_projects(&revision, || {
                let cfg = config::load()?;
                anyhow::ensure!(
                    cfg.skiff_agent.tasks.get(name) == Some(expected),
                    "Task type {name} changed. Reopen Task types."
                );
                config::remove_task_type(name)
            })?;
            Ok(())
        }
    }
}

/// Edit: makes the type's file when it is missing, then opens it as Open with ›
/// Text files says. A terminal tool has no peek here, so the default app opens
/// the file. False: no app opens it.
fn open_file(name: &str) -> Result<bool, String> {
    let cfg = config::load().map_err(fail)?;
    let dir = skiff_client::skipper::folder(&cfg).map_err(fail)?;
    let path = skiff_core::tasks::edit_file(&dir, name).map_err(fail)?;
    let open = cfg.open;
    let cwd = path
        .parent()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"));
    match skiff_core::open::plan_text(&path, &open) {
        Plan::Run(script) if !skiff_core::open::previews_text(&open) => {
            skiff_core::open::start(&script, &cwd)
                .map(|_| true)
                .map_err(fail)
        }
        _ => Ok(skiff_core::open::open_default(&path).is_ok()),
    }
}

/// `TASK_TYPE_NAME`: lowercase letters, digits and `-`, not `-` first.
fn name_ok(name: &str) -> bool {
    let part = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    name.chars().next().is_some_and(part) && name.chars().all(|c| part(c) || c == '-')
}

/// `fileSize`: "640 B", "3.4 KB".
fn file_size(n: u64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else {
        format!("{:.1} KB", n as f64 / 1024.)
    }
}

impl Workspace {
    fn task(&self, name: &str) -> Option<&TaskType> {
        self.settings
            .as_ref()?
            .tasks
            .tasks
            .as_ref()?
            .iter()
            .find(|(t, _)| t.name == name)
            .map(|(t, _)| t)
    }

    /// The page reads its task types, and makes its fields when it is on screen.
    pub fn open_tasks(&mut self, shown: bool, cx: &mut Context<Self>) {
        if shown {
            // The agent pickers list the agents as skiffd has them now.
            self.send(Command::Agents(None));
            // A new row that lost the keys goes.
            if !self.input_focused(NEW) {
                if let Some(s) = &mut self.settings {
                    s.tasks.adding = false;
                }
                self.input_drop(NEW);
            }
            self.tasks_fields();
        }
        self.bg(cx, read, |this, result, _| this.tasks_read(result));
    }

    /// A read ended: the rows and their fields follow it.
    fn tasks_read(&mut self, result: Read) {
        let Some(s) = &mut self.settings else {
            return;
        };
        match result {
            Ok((rows, agent)) => {
                s.tasks.tasks = Some(rows);
                s.tasks.agent = agent;
            }
            Err(e) => s.tasks.error = Some(e),
        }
        self.tasks_fields();
    }

    /// One name field and one model field for each task type, with the saved text.
    fn tasks_fields(&mut self) {
        let Some(rows) = self.settings.as_ref().and_then(|s| s.tasks.tasks.as_ref()) else {
            return;
        };
        let rows: Vec<(String, String)> = rows
            .iter()
            .map(|(t, _)| (t.name.clone(), t.model.clone().unwrap_or_default()))
            .collect();
        for (name, model) in rows {
            self.input_set(&format!("{TYPE}{name}"), &name, false);
            self.input_set(&format!("{MODEL}{name}"), &model, false);
        }
    }

    /// The error line says `error`, and each field shows its saved text again.
    fn tasks_settle(&mut self, error: Option<String>) {
        if let Some(s) = &mut self.settings {
            s.tasks.error = error;
        }
        self.tasks_fields();
    }

    /// Saves one change, then reads the task types again.
    fn edit_tasks(&mut self, edit: Edit, cx: &mut Context<Self>) {
        let adds = matches!(edit, Edit::Add(..));
        self.bg(
            cx,
            move || apply(&edit).map_err(fail).and_then(|_| read()),
            move |this, result: Read, _| match result {
                Ok(read) => {
                    if adds {
                        if let Some(s) = &mut this.settings {
                            s.tasks.adding = false;
                        }
                        if !this.input_focused(NEW) {
                            this.input_drop(NEW);
                        }
                    }
                    if let Some(s) = &mut this.settings {
                        s.tasks.error = None;
                    }
                    this.tasks_read(Ok(read));
                }
                Err(e) => this.tasks_settle(Some(e)),
            },
        );
    }

    /// The agent of a new task type: the Skipper's while it is on, else the first one on.
    fn new_task_agent(&self) -> Option<String> {
        let agents = self.agents.as_deref()?;
        let first = agents.iter().find(|a| a.enabled || a.custom)?;
        let set = self
            .settings
            .as_ref()
            .and_then(|s| s.tasks.agent.as_deref());
        Some(
            skiff_client::skipper::choose(agents, set)
                .unwrap_or(first)
                .id
                .clone(),
        )
    }

    /// Add task type…: a new row takes the keys for its name.
    fn add_task(&mut self) {
        let agent = self.new_task_agent();
        let Some(s) = &mut self.settings else {
            return;
        };
        if agent.is_none() {
            s.tasks.error = Some("No agent is on.".into());
            return;
        }
        s.tasks.adding = true;
        let text = self.input_text(NEW).to_owned();
        self.input_open(NEW, &text);
    }

    /// The new row gave up the keys: a name adds the type, no name takes the row away.
    fn commit_new_task(&mut self, name: &str, cx: &mut Context<Self>) {
        if name.is_empty() {
            if let Some(s) = &mut self.settings {
                s.tasks.adding = false;
            }
            self.input_drop(NEW);
            return;
        }
        if !name_ok(name) {
            return self.tasks_settle(Some(BAD_NAME.into()));
        }
        match self.new_task_agent() {
            Some(agent) => self.edit_tasks(Edit::Add(name.to_owned(), agent), cx),
            None => self.tasks_settle(Some("No agent is on.".into())),
        }
    }

    /// Edit: the type's instruction file opens. The sizes read again after it.
    fn edit_task_file(&mut self, name: &str, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.settings {
            s.tasks.type_errors.retain(|e| e.0 != name);
        }
        let (work, own) = (name.to_owned(), name.to_owned());
        self.bg(
            cx,
            move || open_file(&work),
            move |this, result: Result<bool, String>, cx| {
                let why = match result {
                    Ok(true) => None,
                    Ok(false) => Some(format!("No app opens {own}.md.")),
                    Err(e) => Some(e),
                };
                if let (Some(why), Some(s)) = (why, &mut this.settings) {
                    s.tasks.type_errors.push((own, why));
                }
                this.open_tasks(false, cx);
            },
        );
    }

    /// A name field renames its type. A model field saves the model; empty is the agent's default.
    pub fn commit_tasks(&mut self, key: &str, text: &str, cx: &mut Context<Self>) {
        let value = text.trim();
        if key == NEW {
            return self.commit_new_task(value, cx);
        }
        if let Some(old) = key.strip_prefix(TYPE) {
            if value == old {
                return self.tasks_fields();
            }
            if value.is_empty() {
                return self.tasks_settle(Some("A name is needed.".into()));
            }
            if !name_ok(value) {
                return self.tasks_settle(Some(format!("{BAD_NAME} {old} keeps its name.")));
            }
            return self.edit_tasks(Edit::Rename(old.to_owned(), value.to_owned()), cx);
        }
        if let Some(name) = key.strip_prefix(MODEL) {
            let Some(task) = self.task(name) else {
                return;
            };
            if value == task.model.as_deref().unwrap_or_default() {
                return self.tasks_fields();
            }
            if value.chars().any(char::is_whitespace) {
                return self.tasks_settle(Some(BAD_MODEL.into()));
            }
            let edit = Edit::Set(
                name.to_owned(),
                task.agent.clone(),
                (!value.is_empty()).then(|| value.to_owned()),
            );
            self.edit_tasks(edit, cx);
        }
    }

    /// A pick in a row's agent picker: the type keeps its model when the new agent takes one.
    pub fn pick_tasks(&mut self, key: &str, value: &str, cx: &mut Context<Self>) {
        let Some(name) = key.strip_prefix(AGENT) else {
            return;
        };
        let Some(task) = self.task(name) else {
            return;
        };
        if value == task.agent {
            return;
        }
        let edit = Edit::Set(name.to_owned(), value.to_owned(), task.model.clone());
        self.edit_tasks(edit, cx);
    }

    /// Only the destructive dialog submits this action. A refresh can replace the row.
    pub fn remove_task_type_confirmed(
        &mut self,
        name: String,
        expected: config::TaskRow,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = self.settings.as_ref().filter(|s| s.tab == Tab::Tasks) else {
            return;
        };
        let current = s.tasks.tasks.as_ref().is_some_and(|rows| {
            rows.iter()
                .any(|(task, row)| task.name == name && row == &expected)
        });
        if current {
            self.edit_tasks(Edit::Remove(name, expected), cx);
        }
    }

    /// The count on the page's tab: the task types.
    pub fn count_tasks(&self) -> String {
        self.settings
            .as_ref()
            .and_then(|s| s.tasks.tasks.as_ref())
            .map(|rows| rows.len().to_string())
            .unwrap_or_default()
    }

    /// One task type: its name, agent, model, instruction file, then Edit and −.
    fn task_row(&self, row: &Row, window: &Window, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let (task, saved) = row;
        let name = task.name.clone();
        let agents: &[AgentInfo] = self.agents.as_deref().unwrap_or_default();
        let known = agents.iter().find(|a| a.id == task.agent);
        let kind = self.set_name_field(&format!("{TYPE}{name}"), window, cx);
        let mut options: Vec<(String, String)> = agents
            .iter()
            .filter(|a| a.enabled || a.custom)
            .map(|a| {
                let label = if a.custom {
                    format!("{} (custom)", a.id)
                } else {
                    a.id.clone()
                };
                (a.id.clone(), label)
            })
            .collect();
        // A row keeps an agent that is off or gone, so the picker shows the truth.
        if !options.iter().any(|o| o.0 == task.agent) {
            let label = if known.is_some() {
                format!("{} (off)", task.agent)
            } else {
                format!("{} (gone)", task.agent)
            };
            options.insert(0, (task.agent.clone(), label));
        }
        let shown = options
            .iter()
            .find(|o| o.0 == task.agent)
            .map(|o| o.1.clone())
            .unwrap_or_default();
        let agent = self.set_picker(
            &format!("{AGENT}{name}"),
            &format!("{name} agent"),
            &shown,
            false,
            options,
            &task.agent,
            cx,
        );
        // A custom agent sets its model itself. A gone agent has none.
        let takes_model =
            known.is_some_and(|a| !a.custom && skiff_core::tasks::model_flag(&a.id).is_some());
        let model = if !takes_model {
            div()
                .px(px(12.))
                .truncate()
                .text_size(px(12.))
                .text_color(rgb(t.text_dim))
                .child(if known.is_some() { "set by agent" } else { "" })
                .into_any_element()
        } else {
            self.set_field(
                &format!("{MODEL}{name}"),
                "agent's default",
                true,
                window,
                cx,
            )
        };
        let none = task.instructions.is_none();
        let state = div()
            .size_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .text_size(px(12.))
            .whitespace_nowrap()
            .when(none, |d| d.text_color(rgb(t.text_dim)))
            .child(
                div()
                    .size(px(8.))
                    .flex_none()
                    .bg(rgb(if none { t.rule_strong } else { t.ok })),
            )
            .child(
                task.instructions
                    .map_or_else(|| "none".to_owned(), file_size),
            )
            .into_any_element();
        let edit_name = name.clone();
        let expected = saved.clone();
        let end = div()
            .size_full()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(8.))
            .px(px(12.))
            .text_size(px(12.))
            .child(self.set_btn(
                format!("task-edit:{name}"),
                "Edit",
                Btn::Std,
                Some(Self::press(cx, move |this, _, _, cx| {
                    this.edit_task_file(&edit_name, cx);
                    cx.notify();
                })),
                cx,
            ))
            .child(self.glyph_btn(
                format!("task-rm:{name}"),
                "−",
                "Remove…",
                Some(Self::press(cx, move |this, _, _, cx| {
                    this.confirm = Some(Confirm {
                        title: format!("Remove task type {name}?"),
                        body: format!("Skiff keeps types/{name}.md."),
                        action: "Remove".into(),
                        act: Act::RemoveTaskType(name.clone(), expected.clone()),
                    });
                    cx.notify();
                })),
                true,
                cx,
            ))
            .into_any_element();
        self.set_row(&COLS, vec![kind, agent, model, state, end])
            .into_any_element()
    }

    /// The row of a new task type: its name field, and the agent it starts with.
    fn new_task_row(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        self.set_row(
            &COLS,
            vec![
                self.set_field(NEW, "New task type", false, window, cx),
                self.cell_text(self.new_task_agent().unwrap_or_default()),
                self.cell_none(),
                self.cell_none(),
                self.cell_none(),
            ],
        )
        .into_any_element()
    }

    /// The page: its head with Add task type…, the column heads, then one row for each type.
    pub fn page_tasks(&self, window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let state = self.settings.as_ref().map(|s| &s.tasks);
        let error = state.and_then(|s| s.error.as_deref());
        // Until the first read ends, the page is its head.
        let Some(tasks) = state.and_then(|s| s.tasks.as_deref()) else {
            let mut rows = vec![self.set_head("Task types", Vec::new(), cx)];
            if let Some(e) = error {
                rows.push(self.set_error(e));
            }
            return rows;
        };
        let mut acts = Vec::new();
        acts.push(
            self.set_btn(
                "tasks-add",
                "Add task type…",
                Btn::Go,
                Some(Self::press(cx, |this, _, _, cx| {
                    this.add_task();
                    cx.notify();
                })),
                cx,
            )
            .into_any_element(),
        );
        let mut rows = vec![
            self.set_head("Task types", acts, cx),
            self.set_cols(&[
                (COLS[0], "Type"),
                (COLS[1], "Agent"),
                (COLS[2], "Model"),
                (COLS[3], "Instructions"),
                (COLS[4], ""),
            ]),
        ];
        let type_errors = state.map(|s| s.type_errors.as_slice()).unwrap_or_default();
        for row in tasks {
            let (task, _) = row;
            rows.push(self.task_row(row, window, cx));
            // One error row under the row it is about.
            for (_, why) in type_errors.iter().filter(|e| e.0 == task.name) {
                rows.push(self.set_error(why));
            }
        }
        if state.is_some_and(|s| s.adding) {
            rows.push(self.new_task_row(window, cx));
        }
        if let Some(e) = error {
            rows.push(self.set_error(e));
        }
        rows
    }
}
