//! Settings › Agents, as `appearance/settingsAgents.ts` draws it: one row
//! for each agent with its switch, name, program, flags and status, then the
//! two word lists that make the names of new agent sessions.
use std::path::PathBuf;

use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, PathPromptOptions,
    SharedString, Styled, Window, div, prelude::FluentBuilder, px, rgb,
};
use skiff_core::project::AgentInfo;

use super::{
    Tab,
    kit::{Btn, Col},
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

const COLS: [Col; 5] = [
    Col::W(56.),
    Col::W(160.),
    Col::W(300.),
    Col::Grow,
    Col::Grow,
];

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
    pub fn open_agents(&mut self, shown: bool, _: &mut Context<Self>) {
        if shown {
            self.send(Command::Agents(None));
            self.agents_fields();
        }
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
        if self.settings.as_ref().is_some_and(|s| s.tab == Tab::Agents)
            && expected.used_by.is_none()
            && self.agent(&expected.id) == Some(expected.as_ref())
        {
            self.edit_agents(AgentEdit::Remove(expected));
        }
    }

    fn edit_agents(&mut self, edit: AgentEdit) {
        if let Some(s) = &mut self.settings {
            s.error = None;
        }
        self.send(Command::Agents(Some(edit)));
    }

    /// The switch of a row: the agent goes on or off in the + menu.
    fn toggle_agent(&mut self, id: &str) {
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
        self.edit_agents(AgentEdit::Enabled(on));
    }

    /// Change… and Choose…: the program comes from the system's file picker.
    /// Add agent… takes the file's name as the agent's name.
    fn pick_program(&mut self, agent: Option<String>, cx: &mut Context<Self>) {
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
                view.edit_agents(AgentEdit::Program(id, command));
                cx.notify();
            });
        })
        .detach();
    }

    /// A pick in a row's Flags picker: the command keeps its program and its other flags.
    pub fn pick_agents(&mut self, key: &str, value: &str, _: &mut Context<Self>) {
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
        self.edit_agents(AgentEdit::Program(id, command));
    }

    /// A name field renames its agent. A word list saves its words; an empty list goes back to the defaults.
    pub fn commit_agents(&mut self, key: &str, text: &str, _: &mut Context<Self>) {
        if let Some(id) = key.strip_prefix("set.agents.name.") {
            let name = text.trim();
            if name.is_empty() || name == id {
                self.input_drop(key);
                self.input_set(key, id, false);
            } else {
                self.edit_agents(AgentEdit::Rename(id.to_owned(), name.to_owned()));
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
    fn agent_row(&self, a: &AgentInfo, window: &Window, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let id = a.id.clone();
        let toggle_id = id.clone();
        let switch = self
            .set_switch(
                format!("agent-on:{id}"),
                a.enabled,
                (a.installed).then(|| -> Box<dyn Fn(&mut Self, bool, &mut Context<Self>)> {
                    Box::new(move |this, _, _| this.toggle_agent(&toggle_id))
                }),
                cx,
            )
            .accessibility_label(crate::i18n::arg(
                if a.enabled { "settings.agents.isOn" } else { "settings.agents.isOff" },
                "id",
                &a.id,
            ))
            .into_any_element();
        let name = self.set_name_field(&format!("set.agents.name.{id}"), window, cx);
        let program = a
            .path
            .clone()
            .or_else(|| a.command.split_whitespace().next().map(str::to_owned))
            .filter(|_| a.installed)
            .map(|p| short_path(&p))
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
            .child(self.set_btn(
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
                                act: Act::RemoveAgent(expected.clone()),
                            });
                            cx.notify();
                        })
                    }),
                    true,
                    cx,
                ),
            )
            .into_any_element();
        self.set_row(&COLS, vec![switch, name, program, flags, status])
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
                        this.edit_agents(AgentEdit::Restore);
                        cx.notify();
                    })),
                    cx,
                )
                .into_any_element(),
            );
        }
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
        let mut rows = vec![
            self.set_head(tr("settings.tab.agents"), acts, cx),
            self.set_cols(&[
                (COLS[0], ""),
                (COLS[1], tr("settings.agents.colAgent")),
                (COLS[2], tr("settings.agents.colProgram")),
                (COLS[3], tr("settings.agents.colFlags")),
                (COLS[4], tr("settings.colStatus")),
            ]),
        ];
        rows.extend(agents.iter().map(|a| self.agent_row(a, window, cx)));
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
}
