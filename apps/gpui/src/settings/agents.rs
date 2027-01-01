//! Settings › Agents, as `appearance/settingsAgents.ts` draws it: one row
//! for each agent with its switch, name, program, flags and status, then the
//! two word lists that make the names of new agent sessions.
use std::path::PathBuf;

use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, PathPromptOptions,
    SharedString, Styled, Window, div, prelude::FluentBuilder, px, rgb,
};
use skiff_client::host::{data, restore_agent};
use skiff_core::project::AgentInfo;
use skiff_host_api::{AgentEdit as HostEdit, Capability, HostAgent};

use super::{
    Tab,
    kit::{Btn, Col},
    page_width,
    stops::Kind,
};
use crate::i18n::{fill, tn, tr};
use crate::{
    Workspace,
    daemon::{AgentEdit, Command},
    inputs::Look,
    store,
    ui::{Act, Confirm},
};

/// The agents Skiff ships with. Restore defaults brings back any that the person removed.
const DEFAULT_AGENTS: [&str; 8] = [
    "claude", "codex", "gemini", "grok", "opencode", "hermes", "kimi", "pi",
];

/// The words of new agent names: a title, then a name.
pub const DEFAULT_RANKS: [&str; 12] = [
    "Captain",
    "First Mate",
    "Bosun",
    "Commodore",
    "Quartermaster",
    "Deckhand",
    "Buccaneer",
    "Corsair",
    "Skipper",
    "Sea Dog",
    "Navigator",
    "Privateer",
];
pub const DEFAULT_NOUNS: [&str; 24] = [
    "Anchovy",
    "Barnacle",
    "Blackbeard",
    "Cannon",
    "Cutlass",
    "Doubloon",
    "Galleon",
    "Jolly Roger",
    "Kraken",
    "Marlin",
    "Mermaid",
    "Parrot",
    "Pegleg",
    "Pelican",
    "Porthole",
    "Rumrunner",
    "Sextant",
    "Starfish",
    "Tidepool",
    "Tortuga",
    "Treasure",
    "Triton",
    "Tugboat",
    "Whirlpool",
];

/// `agentNameList`: the person's own words for a list, else the defaults.
pub fn name_list(list: &str) -> Vec<String> {
    store::lines(&format!("agentNames.{list}")).unwrap_or_else(|| {
        let defaults: &[&str] = if list == "ranks" {
            &DEFAULT_RANKS
        } else {
            &DEFAULT_NOUNS
        };
        defaults.iter().map(|s| (*s).to_owned()).collect()
    })
}

/// The pick of the remove dialog for an agent of a remote Host: the agent's id follows.
const REMOVE: &str = "set.agents.remove.";

/// What the page keeps of a remote Host's `[agents]`.
#[derive(Default)]
pub struct State {
    /// The revision the next change is made from. `None`: not read.
    revision: Option<String>,
}

/// One read of a remote Host's agents, or one answer to a change.
type HostRead = Result<(Vec<HostAgent>, String), String>;

/// Match the .g-agents grid in settings.css. Program yields space first.
fn columns(width: f32) -> [Col; 5] {
    let (switch, name, program_min, program_max, flags_min, status_min) = if width <= 900. {
        (44., 100., 110., 264., 150., 150.)
    } else {
        (56., 160., 170., 300., 200., 160.)
    };
    let room = width - switch - name;
    let program = (room - flags_min - status_min).clamp(program_min, program_max);
    let flags = ((room - program) / 2.).max(flags_min);
    let status = (room - program - flags).max(status_min);
    [switch, name, program, flags, status].map(Col::W)
}

/// The words of a command after its program.
fn flags_of(a: &AgentInfo) -> Vec<&str> {
    a.command.split_whitespace().skip(1).collect()
}

/// `splitFlags`: does the command hold a flag that skips approvals, and the other flags.
/// A listed flag can be two words.
fn split_flags(a: &AgentInfo) -> (bool, Vec<String>) {
    let words = flags_of(a);
    let known: Vec<Vec<&str>> = a
        .skip_approvals
        .iter()
        .map(|k| k.split(' ').collect())
        .collect();
    let (mut skip, mut rest, mut at) = (false, Vec::new(), 0);
    while at < words.len() {
        match known
            .iter()
            .find(|k| !k.is_empty() && words[at..].starts_with(k))
        {
            Some(hit) => {
                skip = true;
                at += hit.len();
            }
            None => {
                rest.push(words[at].to_owned());
                at += 1;
            }
        }
    }
    (skip, rest)
}

/// The program's path with `~` for home.
fn short_path(p: &str) -> String {
    let mut parts = p.splitn(4, '/');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(""), Some("home" | "Users"), Some(_), Some(rest)) => format!("~/{rest}"),
        _ => p.to_owned(),
    }
}

impl Workspace {
    fn agent(&self, id: &str) -> Option<&AgentInfo> {
        self.agents.as_ref()?.iter().find(|a| a.id == id)
    }

    /// The page reads the agents as skiffd lists them now, and makes its fields.
    pub fn open_agents(&mut self, shown: bool, cx: &mut Context<Self>) {
        if !shown {
            return;
        }
        if self.remote() {
            self.agents_fields();
            // A Host without `agent_config` lists its agents through skiffd.
            if self.host_can(Capability::agent_config()).is_none() {
                self.send(Command::Agents(None));
            }
            return self.read_host_agents(cx);
        }
        self.send(Command::Agents(None));
        self.agents_fields();
    }

    /// Reads the remote Host's `[agents]` and the revision of its next change.
    fn read_host_agents(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.host_can(Capability::agent_config()) else {
            return;
        };
        self.bg_host(
            cx,
            c,
            |c| async move { data::agent_config(&c).await.map_err(data::message) },
            |this, got: HostRead, _| this.host_agents_read(got),
        );
    }

    fn host_agents_read(&mut self, got: HostRead) {
        match got {
            Ok((agents, revision)) => {
                if let Some(s) = &mut self.settings {
                    s.agents.revision = Some(revision);
                }
                self.agents = Some(agents.into_iter().map(restore_agent).collect());
                self.agents_fields();
            }
            Err(e) => {
                if let Some(s) = &mut self.settings {
                    s.agents.revision = None;
                    s.error = Some(e);
                }
            }
        }
    }

    /// One change of the remote Host's `[agents]`, sent one time from the
    /// revision the page read. `expected`: the row the person confirmed; a
    /// row that changed stays, and the page reads the agents again.
    fn edit_host_agents(
        &mut self,
        edit: HostEdit,
        expected: Option<AgentInfo>,
        cx: &mut Context<Self>,
    ) {
        let Some(c) = self.host_can(Capability::agent_config()) else {
            return self.agents_fields();
        };
        let Some(s) = &mut self.settings else { return };
        s.error = None;
        let Some(revision) = s.agents.revision.take() else {
            self.agents_fields();
            return self.read_host_agents(cx);
        };
        self.bg_host(
            cx,
            c,
            move |c| async move {
                if let Some(expected) = expected {
                    match data::agent_config(&c).await {
                        Ok((rows, current)) => {
                            if current != revision
                                || !rows.into_iter().map(restore_agent).any(|a| a == expected)
                            {
                                return Err(None);
                            }
                        }
                        Err(e) => return Err(Some(data::message(e))),
                    }
                }
                data::agent_edit(&c, &revision, edit)
                    .await
                    .map_err(|e| Some(data::message(e)))
            },
            |this, out: Result<(Vec<HostAgent>, String), Option<String>>, cx| match out {
                Ok(read) => this.host_agents_read(Ok(read)),
                Err(why) => {
                    if let Some(s) = &mut this.settings {
                        s.error = why;
                    }
                    this.agents_fields();
                    this.read_host_agents(cx);
                }
            },
        );
    }

    /// One name field for each agent, and the two word lists.
    pub fn agents_fields(&mut self) {
        if self.settings.is_none() {
            return;
        }
        let ids: Vec<String> = self.agents.iter().flatten().map(|a| a.id.clone()).collect();
        for id in ids {
            self.input_set(&format!("set.agents.name.{id}"), &id, false);
        }
        for list in ["ranks", "nouns"] {
            self.input_set(
                &format!("set.agents.{list}"),
                &name_list(list).join("\n"),
                true,
            );
        }
    }

    pub fn remove_agent_confirmed(&mut self, expected: Box<AgentInfo>) {
        if !self.remote()
            && self.settings.as_ref().is_some_and(|s| s.tab == Tab::Agents)
            && expected.used_by.is_none()
            && self.agent(&expected.id) == Some(expected.as_ref())
        {
            if let Some(s) = &mut self.settings {
                s.error = None;
            }
            self.send(Command::Agents(Some(AgentEdit::Remove(expected))));
        }
    }

    /// One change of the shown Host's agents: this computer's config, or a
    /// remote Host's through its skiff-host. Nothing of a remote Host's
    /// change is written here.
    fn edit_agents(&mut self, edit: AgentEdit, cx: &mut Context<Self>) {
        if self.remote() {
            let (edit, expected) = match edit {
                AgentEdit::Enabled(agents) => (HostEdit::Enabled { agents }, None),
                AgentEdit::Program(agent, command) => (HostEdit::Command { agent, command }, None),
                AgentEdit::Rename(agent, name) => (HostEdit::Rename { agent, name }, None),
                AgentEdit::Remove(row) => (
                    HostEdit::Remove {
                        agent: row.id.clone(),
                    },
                    Some(*row),
                ),
                AgentEdit::Restore => (HostEdit::Restore, None),
            };
            return self.edit_host_agents(edit, expected, cx);
        }
        if let Some(s) = &mut self.settings {
            s.error = None;
        }
        self.send(Command::Agents(Some(edit)));
    }

    /// The switch of a row: the agent goes on or off in the + menu.
    fn toggle_agent(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(agents) = &self.agents else { return };
        let mut on: Vec<String> = agents
            .iter()
            .filter(|a| a.enabled)
            .map(|a| a.id.clone())
            .collect();
        match on.iter().position(|x| x == id) {
            Some(at) => {
                on.remove(at);
            }
            None => on.push(id.to_owned()),
        }
        self.edit_agents(AgentEdit::Enabled(on), cx);
    }

    /// Change… and Choose…: the program comes from the system's file picker.
    /// Add agent… takes the file's name as the agent's name.
    fn pick_program(&mut self, agent: Option<String>, cx: &mut Context<Self>) {
        // The picker lists this computer's files: a remote Host's program is not one of them.
        if self.remote() {
            return;
        }
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                if agent.is_some() {
                    tr("settings.agents.colProgram")
                } else {
                    tr("settings.agents.add")
                }
                .into(),
            ),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut picked))) = paths.await else {
                return;
            };
            if picked.is_empty() {
                return;
            }
            let path: PathBuf = picked.remove(0);
            let _ = this.update(cx, |view, cx| {
                if view.remote() {
                    return;
                }
                let program = path.display().to_string();
                let (id, command) = match agent {
                    Some(id) => {
                        let flags = view
                            .agent(&id)
                            .map(|a| flags_of(a).join(" "))
                            .unwrap_or_default();
                        (id, format!("{program} {flags}").trim().to_owned())
                    }
                    None => (crate::base_name(&path), program),
                };
                view.edit_agents(AgentEdit::Program(id, command), cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// A pick in a row's Flags picker: the command keeps its program and its other flags.
    pub fn pick_agents(&mut self, key: &str, value: &str, cx: &mut Context<Self>) {
        // The remove dialog of a remote Host's agent said yes.
        if let Some(id) = key.strip_prefix(REMOVE) {
            if self.remote()
                && self.settings.as_ref().is_some_and(|s| s.tab == Tab::Agents)
                && let Some(row) = self.agent(id).filter(|a| a.used_by.is_none()).cloned()
                && serde_json::to_string(&row).ok().as_deref() == Some(value)
            {
                self.edit_agents(AgentEdit::Remove(Box::new(row)), cx);
            }
            return;
        }
        let Some(id) = key.strip_prefix("set.agents.flags.") else {
            return;
        };
        let Some(a) = self.agent(id) else { return };
        let (_, rest) = split_flags(a);
        let mut words = vec![
            a.command
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .to_owned(),
        ];
        words.extend(rest);
        if value == "skip"
            && let Some(flag) = a.skip_approvals.first()
        {
            words.push(flag.clone());
        }
        let (id, command) = (id.to_owned(), words.join(" "));
        self.edit_agents(AgentEdit::Program(id, command), cx);
    }

    /// A name field renames its agent. A word list saves its words; an empty list goes back to the defaults.
    pub fn commit_agents(&mut self, key: &str, text: &str, cx: &mut Context<Self>) {
        if let Some(id) = key.strip_prefix("set.agents.name.") {
            let name = text.trim();
            if name.is_empty() || name == id || self.agents_read_only() {
                self.input_drop(key);
                self.input_set(key, id, false);
            } else {
                self.edit_agents(AgentEdit::Rename(id.to_owned(), name.to_owned()), cx);
            }
            return;
        }
        for list in ["ranks", "nouns"] {
            if key == format!("set.agents.{list}") {
                let words: Vec<&str> = text
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .collect();
                if let Err(e) = store::try_set(
                    &format!("agentNames.{list}"),
                    (!words.is_empty()).then(|| words.join("\n")).as_deref(),
                ) {
                    if let Some(s) = self.settings.as_mut() {
                        s.error = Some(format!("{e:#}"));
                    }
                    return;
                }
                self.input_drop(key);
                self.input_set(key, &name_list(list).join("\n"), true);
            }
        }
    }

    /// A remote Host that does not offer `agent_config`: its agents show, and none changes.
    fn agents_read_only(&self) -> bool {
        self.host_lacks(Capability::agent_config())
    }

    pub fn count_agents(&self) -> String {
        let agents = self.agents.as_deref().unwrap_or_default();
        fill(
            tr("settings.ofCount"),
            &[
                (
                    "on",
                    &agents.iter().filter(|a| a.enabled).count().to_string(),
                ),
                ("all", &agents.len().to_string()),
            ],
        )
    }

    /// One agent: its switch, name, program, flags and status.
    fn agent_row(
        &self,
        index: usize,
        a: &AgentInfo,
        cols: &[Col; 5],
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let id = a.id.clone();
        let toggle_id = id.clone();
        let switch = self
            .set_switch(
                format!("agent-on:{id}"),
                a.enabled,
                (a.installed).then(|| -> Box<dyn Fn(&mut Self, bool, &mut Context<Self>)> {
                    Box::new(move |this, _, cx| this.toggle_agent(&toggle_id, cx))
                }),
                cx,
            )
            .accessibility_label(crate::i18n::arg(
                if a.enabled { "settings.agents.isOn" } else { "settings.agents.isOff" },
                "id",
                &a.id,
            ))
            .into_any_element();
        // The agent's glyph leads its name field.
        let name = div()
            .size_full()
            .flex()
            .items_center()
            .pl(px(12.))
            .child(self.agent_glyph(&a.id, Some(&a.command), 14.))
            .child(div().flex_1().min_w_0().h_full().child(self.set_name_field(
                &format!("set.agents.name.{id}"),
                window,
                cx,
            )))
            .into_any_element();
        let program = a
            .path
            .clone()
            .or_else(|| a.command.split_whitespace().next().map(str::to_owned))
            .filter(|_| a.installed)
            // A remote Host's path shows as the Host gave it: this computer's home does not apply.
            .map(|p| if self.remote() { p } else { short_path(&p) })
            .unwrap_or_default();
        // A long path keeps its end.
        let shown: Vec<char> = program.chars().collect();
        let program = if shown.len() > 27 {
            format!("…{}", shown[shown.len() - 26..].iter().collect::<String>())
        } else {
            program
        };
        let change_id = id.clone();
        let program = div()
            .size_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .px(px(12.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family("JetBrains Mono")
                    .text_size(px(12.))
                    .text_color(rgb(t.text_2))
                    .child(program),
            )
            // Change… and Choose… pick a file of this computer.
            .when(!self.remote(), |d| {
                d.child(self.set_btn(
                    format!("agent-prog:{id}"),
                    if a.installed {
                        tr("skipper.change")
                    } else {
                        tr("settings.agents.choose")
                    },
                    Btn::Std,
                    Some(Self::press(cx, move |this, _, _, cx| {
                        this.pick_program(Some(change_id.clone()), cx);
                        cx.notify();
                    })),
                    cx,
                ))
            })
            .into_any_element();
        let (skip, rest) = split_flags(a);
        let can_pick = !a.skip_approvals.is_empty() && a.installed;
        let flags = if !a.skip_approvals.is_empty() {
            let options = if can_pick {
                vec![
                    ("ask".to_owned(), tr("settings.agents.flagAsk").to_owned()),
                    ("skip".to_owned(), tr("settings.agents.flagSkip").to_owned()),
                ]
            } else {
                Vec::new()
            };
            self.set_picker(
                &format!("set.agents.flags.{id}"),
                &fill(tr("settings.agents.flagsOf"), &[("id", &id)]),
                if skip {
                    tr("settings.agents.flagSkip")
                } else {
                    tr("settings.agents.flagAsk")
                },
                false,
                options,
                if skip { "skip" } else { "ask" },
                cx,
            )
        } else if !rest.is_empty() {
            self.cell_dim(tn("settings.agents.flagCount", rest.len(), &[]))
        } else {
            self.cell_none()
        };
        let expected = Box::new(a.clone());
        let kept = a.used_by.is_some();
        let remote = self.remote();
        let status = div()
            .size_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .text_size(px(12.))
            .when(!a.installed, |d| d.text_color(rgb(t.text_dim)))
            .child(div().size(px(8.)).flex_none().bg(rgb(if a.installed {
                t.ok
            } else {
                t.rule_strong
            })))
            .child(if a.installed {
                tr("settings.agents.installed")
            } else {
                tr("settings.agents.missing")
            })
            .child(div().flex_1())
            .child(
                // − takes away an agent that nothing starts.
                self.glyph_btn(
                    format!("agent-rm:{id}"),
                    "−",
                    tr("table.remove"),
                    (!kept).then(|| {
                        Self::press(cx, move |this, _, _, cx| {
                            let args = [("name", expected.id.as_str())];
                            this.confirm = Some(Confirm {
                                title: fill(tr("settings.agents.removeTitle"), &args),
                                body: fill(tr("settings.agents.removeBody"), &args),
                                action: tr("table.remove").into(),
                                // A remote Host's row goes through the page's pick, with the row as confirmed.
                                act: if remote {
                                    Act::Pick(
                                        format!("{REMOVE}{}", expected.id),
                                        serde_json::to_string(expected.as_ref()).unwrap_or_default(),
                                    )
                                } else {
                                    Act::RemoveAgent(expected.clone())
                                },
                            });
                            cx.notify();
                        })
                    }),
                    true,
                    cx,
                ),
            )
            .into_any_element();
        self.data_row(index, cols, vec![switch, name, program, flags, status])
            .text_color(rgb(if a.enabled { t.text } else { t.text_3 }))
            .into_any_element()
    }

    /// One word list: its band with the count, and its words, one for each line.
    fn names_col(
        &self,
        list: &'static str,
        label: &str,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let key = format!("set.agents.{list}");
        let count = self
            .input_text(&key)
            .lines()
            .filter(|l| !l.trim().is_empty())
            .count();
        let look = Look {
            mono: true,
            size: 13.,
            medium: false,
        };
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .when(list == "nouns", |d| {
                d.border_l_1().border_color(rgb(t.rule))
            })
            .child(self.set_band(label, &count.to_string(), Vec::new()))
            .child(
                self.set_scroller(
                    &format!("names:{list}"),
                    div().flex_1().min_h(px(280.)).bg(rgb(t.bg_deep)),
                    div()
                        .id(SharedString::from(format!("names:{list}")))
                        .px(px(12.))
                        .py(px(8.))
                        .flex()
                        .relative()
                        .child(self.stop(&key, Kind::Field, 0., 6., cx))
                        .child(self.input_el(&key, look, t.text, "", window, cx)),
                ),
            )
            .into_any_element()
    }

    pub fn page_agents(&self, window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let agents: &[AgentInfo] = self.agents.as_deref().unwrap_or_default();
        if self.agents_read_only() {
            return self.page_agents_read_only(agents, cx);
        }
        let mut acts = Vec::new();
        // Only a removed default can come back.
        if DEFAULT_AGENTS
            .iter()
            .any(|d| !agents.iter().any(|a| a.id == *d))
        {
            acts.push(
                self.set_btn(
                    "agents-restore",
                    tr("settings.restoreDefaults"),
                    Btn::Std,
                    Some(Self::press(cx, |this, _, _, cx| {
                        this.edit_agents(AgentEdit::Restore, cx);
                        cx.notify();
                    })),
                    cx,
                )
                .into_any_element(),
            );
        }
        // Add agent… picks a program file of this computer.
        if !self.remote() {
            acts.push(
                self.set_btn(
                    "agents-add",
                    tr("settings.agents.add"),
                    Btn::Go,
                    Some(Self::press(cx, |this, _, _, cx| {
                        this.pick_program(None, cx);
                        cx.notify();
                    })),
                    cx,
                )
                .into_any_element(),
            );
        }
        let cols = columns(page_width(window));
        let mut rows = vec![
            self.set_head(tr("settings.tab.agents"), acts, cx),
            self.settings_table(
                "agents",
                &[
                    (cols[0], ""),
                    (cols[1], tr("settings.agents.colAgent")),
                    (cols[2], tr("settings.agents.colProgram")),
                    (cols[3], tr("settings.agents.colFlags")),
                    (cols[4], tr("settings.colStatus")),
                ],
                agents
                    .iter()
                    .enumerate()
                    .map(|(i, a)| self.agent_row(i + 2, a, &cols, window, cx))
                    .collect(),
                agents.len(),
            ),
        ];
        if let Some(e) = self.settings.as_ref().and_then(|s| s.error.as_deref()) {
            rows.push(self.set_error(e));
        }
        rows.push(
            div()
                .flex_1()
                .min_h(px(320.))
                .flex()
                .child(self.names_col("ranks", tr("settings.names.titles"), window, cx))
                .child(self.names_col("nouns", tr("settings.names.names"), window, cx))
                .into_any_element(),
        );
        rows
    }

    /// A Host from before `agent_config`: one line for each agent, as the
    /// desktop app lists them, and no control.
    fn page_agents_read_only(&self, agents: &[AgentInfo], cx: &Context<Self>) -> Vec<AnyElement> {
        let mut rows = vec![
            self.set_head(tr("settings.tab.agents"), Vec::new(), cx),
            self.set_note(&fill(
                tr("settings.remote.agentsOld"),
                &[("host", &self.shown_host_name())],
            )),
        ];
        if agents.is_empty() {
            rows.push(self.set_note(tr("settings.remote.noAgents")));
        }
        rows.extend(agents.iter().map(|a| {
            let state = if !a.installed {
                tr("settings.agents.missing")
            } else if a.enabled {
                tr("settings.remote.on")
            } else {
                tr("settings.remote.off")
            };
            self.set_note(&format!("{}: {} ({state})", a.id, a.command))
        }));
        if let Some(e) = self.settings.as_ref().and_then(|s| s.error.as_deref()) {
            rows.push(self.set_error(e));
        }
        rows
    }
}
