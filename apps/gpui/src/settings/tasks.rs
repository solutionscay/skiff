//! Settings › Task types, as `taskTable` in `appearance/skiffAgentSettings.ts`
//! and `appearance/rowTable.ts` draw it: one row for each task type with its
//! name, agent, model and instruction file, and Add task type… in the head.
use crate::i18n;
use std::{collections::HashMap, path::PathBuf, sync::Arc};

use gpui::{
    AnyElement, Context, IntoElement, ParentElement, Styled, Window, div, prelude::FluentBuilder,
    px, rgb,
};
use skiff_client::host::data;
use skiff_core::{config, open::Plan, project::AgentInfo, tasks::TaskType};
use skiff_host_api::{Capability, HostSkipper, SkipperEdit, TaskEdit};

use super::{
    Tab,
    kit::{Btn, Col},
};
use crate::{
    Workspace,
    daemon::Command,
    i18n::{fill, tr},
    icons,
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
    /// Dropping the last sender cancels the check on its original Host.
    checks: HashMap<String, Arc<tokio::sync::oneshot::Sender<()>>>,
    warnings: HashMap<String, String>,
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
        Edit::Remove(name, expected) => config::remove_task_type_checked(name, expected),
    }
}

/// A remote Host's task types, as its `[skiff_agent]` answer has them.
fn host_rows(set: HostSkipper) -> (Vec<Row>, Option<String>) {
    let rows = set
        .tasks
        .into_iter()
        .map(|t| {
            let saved = config::TaskRow {
                agent: t.agent.clone(),
                model: t.saved_model.clone().or_else(|| t.model.clone()),
            };
            let task = TaskType {
                name: t.name,
                agent: t.agent,
                model: t.model,
                // The Host's path, for no use here: this computer opens none.
                file: PathBuf::new(),
                instructions: t.instructions,
                command: t.command,
                error: t.error,
            };
            (task, saved)
        })
        .collect();
    (rows, set.agent)
}

/// One change, as a remote Host takes it.
fn host_edit(edit: Edit) -> SkipperEdit {
    match edit {
        Edit::Add(name, agent) => SkipperEdit::AddTask(TaskEdit {
            name,
            agent,
            model: None,
        }),
        Edit::Set(name, agent, model) => SkipperEdit::Task(TaskEdit { name, agent, model }),
        Edit::Rename(from, to) => SkipperEdit::RenameTask { from, to },
        Edit::Remove(name, expected) => SkipperEdit::RemoveTaskChecked(TaskEdit {
            name,
            agent: expected.agent,
            model: expected.model,
        }),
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
        if self.remote() {
            // The Host's own answer: nothing of this computer's config is read.
            let Some(c) = self.host_can(Capability::skipper_settings()) else {
                return;
            };
            return self.bg_host(
                cx,
                c,
                |c| async move {
                    data::skipper_settings(&c)
                        .await
                        .map(host_rows)
                        .map_err(data::message)
                },
                |this, result: Read, _| this.tasks_read(result),
            );
        }
        self.bg(cx, read, |this, result, _| this.tasks_read(result));
    }

    /// A remote Host that takes no change of its task types: they show, and none changes.
    fn tasks_read_only(&self) -> bool {
        self.host_lacks(Capability::skipper_config())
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
        let (old, saved) = match &edit {
            Edit::Add(name, _) | Edit::Set(name, ..) => (name.clone(), Some(name.clone())),
            Edit::Rename(from, to) => (from.clone(), Some(to.clone())),
            Edit::Remove(name, _) => (name.clone(), None),
        };
        let done = move |this: &mut Self, result: Read, cx: &mut Context<Self>| {
            let ok = result.is_ok();
            this.tasks_edited(adds, result);
            if ok {
                if let Some(s) = &mut this.settings {
                    s.tasks.checks.remove(&old);
                    s.tasks.warnings.remove(&old);
                }
                if let Some(name) = saved {
                    this.check_saved_task(name, cx);
                }
            } else if this.remote() {
                // A refused change can mean the Host's rows moved on.
                this.open_tasks(false, cx);
            }
        };
        if self.remote() {
            let Some(c) = self.host_can(Capability::skipper_config()) else {
                return self.tasks_settle(None);
            };
            return self.bg_host(
                cx,
                c,
                move |c| async move {
                    data::skipper_edit(&c, host_edit(edit))
                        .await
                        .map(host_rows)
                        .map_err(data::message)
                },
                done,
            );
        }
        self.bg(
            cx,
            move || apply(&edit).map_err(fail).and_then(|_| read()),
            done,
        );
    }

    fn check_saved_task(&mut self, name: String, cx: &mut Context<Self>) {
        let remote = self.remote();
        let host = self.host_data();
        let local = self.connection.local_host.clone();
        let Some(s) = &mut self.settings else { return };
        let (cancel, cancelled) = tokio::sync::oneshot::channel();
        let cancel = Arc::new(cancel);
        let current = Arc::downgrade(&cancel);
        s.tasks.checks.insert(name.clone(), cancel);
        let key = name.clone();
        let rt = self.rt.clone();
        self.bg(
            cx,
            move || rt.block_on(async move {
                let c = if remote {
                    host
                } else if let Some(local) = local {
                    Some(local.connection().await?)
                } else {
                    None
                };
                let c = c.ok_or_else(|| data::message(skiff_host_api::Error::TransportLost))?;
                data::check_task(&c, name, cancelled).await.map_err(data::message)
            }),
            move |this, result, _| {
                // A later save, removal or Settings close invalidates this reply.
                if current.upgrade().is_none() {
                    return;
                }
                if let Some(s) = &mut this.settings {
                    s.tasks.checks.remove(&key);
                    if let Err(error) = result {
                        s.tasks.warnings.insert(key, error);
                    }
                }
            },
        );
    }

    /// A change ended: the rows it answered show, or its error.
    fn tasks_edited(&mut self, adds: bool, result: Read) {
        match result {
            Ok(read) => {
                if adds {
                    if let Some(s) = &mut self.settings {
                        s.tasks.adding = false;
                    }
                    if !self.input_focused(NEW) {
                        self.input_drop(NEW);
                    }
                }
                if let Some(s) = &mut self.settings {
                    s.tasks.error = None;
                }
                self.tasks_read(Ok(read));
            }
            Err(e) => self.tasks_settle(Some(e)),
        }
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
            s.tasks.error = Some(i18n::tr("skiffAgent.noAgent").into());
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
            return self.tasks_settle(Some(i18n::tr("tasks.badName").into()));
        }
        match self.new_task_agent() {
            Some(agent) => self.edit_tasks(Edit::Add(name.to_owned(), agent), cx),
            None => self.tasks_settle(Some(i18n::tr("skiffAgent.noAgent").into())),
        }
    }

    /// Edit: the type's instruction file opens. The sizes read again after it.
    fn edit_task_file(&mut self, name: &str, cx: &mut Context<Self>) {
        // The file is on the Host: no app of this computer opens it.
        if self.remote() {
            return;
        }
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
                    Ok(false) => Some(i18n::arg("settings.noApp", "file", format!("{own}.md"))),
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
                return self.tasks_settle(Some(i18n::tr("table.needsName").into()));
            }
            if !name_ok(value) {
                return self.tasks_settle(Some(i18n::fill(i18n::tr("table.keepsName"), &[("why", i18n::tr("tasks.badName")), ("id", &old)])));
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
                return self.tasks_settle(Some(i18n::tr("tasks.badModel").into()));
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
    fn task_row(&self, index: usize, row: &Row, window: &Window, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let (task, saved) = row;
        let name = task.name.clone();
        let agents: &[AgentInfo] = self.agents.as_deref().unwrap_or_default();
        let known = agents.iter().find(|a| a.id == task.agent);
        let kind = self.set_name_field(&format!("{TYPE}{name}"), window, cx);
        let list = || agents.iter().map(|a| (a.id.as_str(), a.command.as_str()));
        let mut options: Vec<(String, String, Option<&'static str>)> = agents
            .iter()
            .filter(|a| a.enabled || a.custom)
            .map(|a| {
                let label = if a.custom {
                    i18n::arg("skipper.custom", "id", &a.id)
                } else {
                    a.id.clone()
                };
                (a.id.clone(), label, Some(icons::agent_id_kind(&a.id, &a.command)))
            })
            .collect();
        // A row keeps an agent that is off or gone, so the picker shows the truth.
        let glyph = icons::agent_in(list(), &task.agent);
        if !options.iter().any(|o| o.0 == task.agent) {
            let label = if known.is_some() {
                i18n::arg("tasks.agentOff", "id", &task.agent)
            } else {
                i18n::arg("tasks.agentGone", "id", &task.agent)
            };
            options.insert(0, (task.agent.clone(), label, Some(glyph)));
        }
        let shown = options
            .iter()
            .find(|o| o.0 == task.agent)
            .map(|o| o.1.clone())
            .unwrap_or_default();
        let agent = self.set_agent_picker(
            &format!("{AGENT}{name}"),
            &i18n::fill(i18n::local("{name} agent", "Agente de {name}", "{name} 的代理"), &[("name", &name)]),
            &shown,
            Some(glyph),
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
                .child(if known.is_some() { i18n::tr("tasks.setByAgent") } else { "" })
                .into_any_element()
        } else {
            self.set_field(
                &format!("{MODEL}{name}"),
                i18n::tr("skipper.agentDefault"),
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
                    .map_or_else(|| i18n::tr("tasks.none").to_owned(), file_size),
            )
            .into_any_element();
        let edit_name = name.clone();
        let expected = saved.clone();
        let local = !self.remote();
        let end = div()
            .size_full()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(8.))
            .px(px(12.))
            .text_size(px(12.))
            // Edit opens the file in an app of this computer.
            .when(local, |d| {
                d.child(self.set_btn(
                    format!("task-edit:{name}"),
                    i18n::tr("skipper.edit"),
                    Btn::Std,
                    Some(Self::press(cx, move |this, _, _, cx| {
                        this.edit_task_file(&edit_name, cx);
                        cx.notify();
                    })),
                    cx,
                ))
            })
            .child(self.glyph_btn(
                format!("task-rm:{name}"),
                "−",
                tr("skipper.remove"),
                Some(Self::press(cx, move |this, _, _, cx| {
                    this.confirm = Some(Confirm {
                        title: fill(tr("tasks.removeTitle"), &[("name", &name)]),
                        body: fill(tr("tasks.removeBody"), &[("name", &name)]),
                        action: tr("table.remove").into(),
                        act: Act::RemoveTaskType(name.clone(), expected.clone()),
                    });
                    cx.notify();
                })),
                true,
                cx,
            ))
            .into_any_element();
        self.data_row(index, &COLS, vec![kind, agent, model, state, end])
            .into_any_element()
    }

    /// The row of a new task type: its name field, and the agent it starts with.
    fn new_task_row(&self, index: usize, window: &Window, cx: &Context<Self>) -> AnyElement {
        self.data_row(
            index,
            &COLS,
            vec![
                self.set_field(NEW, i18n::tr("table.taskType.newName"), false, window, cx),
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
        if self.tasks_read_only() {
            // As the desktop app: the Host's task types, one line each.
            let read = state.and_then(|s| s.tasks.as_deref());
            let host = self.shown_host_name();
            let mut rows = vec![
                self.set_head(i18n::tr("settings.tab.taskTypes"), Vec::new(), cx),
                self.set_note(&fill(
                    tr(if read.is_some() {
                        "settings.remote.skipperOld"
                    } else {
                        "settings.remote.noSkipper"
                    }),
                    &[("host", &host)],
                )),
            ];
            for (task, _) in read.unwrap_or_default() {
                let what = task.command.as_deref().unwrap_or(&task.agent);
                rows.push(self.set_note(&match &task.error {
                    Some(e) => format!("{}: {what} ({e})", task.name),
                    None => format!("{}: {what}", task.name),
                }));
            }
            return rows;
        }
        // Until the first read ends, the page is its head.
        let Some(tasks) = state.and_then(|s| s.tasks.as_deref()) else {
            let mut rows = vec![self.set_head(i18n::tr("settings.tab.taskTypes"), Vec::new(), cx)];
            if let Some(e) = error {
                rows.push(self.set_error(e));
            }
            return rows;
        };
        let mut acts = Vec::new();
        acts.push(
            self.set_btn(
                "tasks-add",
                i18n::tr("skipper.addTask"),
                Btn::Go,
                Some(Self::press(cx, |this, _, _, cx| {
                    this.add_task();
                    cx.notify();
                })),
                cx,
            )
            .into_any_element(),
        );
        let head = self.set_head(i18n::tr("settings.tab.taskTypes"), acts, cx);
        let mut rows = Vec::new();
        let type_errors = state.map(|s| s.type_errors.as_slice()).unwrap_or_default();
        for (i, row) in tasks.iter().enumerate() {
            let (task, _) = row;
            rows.push(self.task_row(i + 2, row, window, cx));
            if let Some(why) = state.and_then(|s| s.warnings.get(&task.name)) {
                rows.push(self.set_error(&i18n::arg("gpui.taskCheckWarning", "error", why)));
            }
            // One error row under the row it is about.
            for (_, why) in type_errors.iter().filter(|e| e.0 == task.name) {
                rows.push(self.set_error(why));
            }
        }
        let adding = state.is_some_and(|s| s.adding);
        if adding {
            rows.push(self.new_task_row(tasks.len() + 2, window, cx));
        }
        let mut rows = vec![
            head,
            self.set_note(tr("gpui.taskCheckNote")),
            self.settings_table(
                "tasks",
                &[
                    (COLS[0], i18n::tr("tasks.colType")),
                    (COLS[1], i18n::tr("settings.agents.colAgent")),
                    (COLS[2], i18n::tr("tasks.colModel")),
                    (COLS[3], i18n::tr("tasks.colInstructions")),
                    (COLS[4], ""),
                ],
                rows,
                tasks.len() + usize::from(adding),
            ),
        ];
        if let Some(e) = error {
            rows.push(self.set_error(e));
        }
        rows
    }
}
