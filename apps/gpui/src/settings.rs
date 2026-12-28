//! Settings, over the side panel and the terminal, as
//! `appearance/settings.ts`, `appearance/settingsAgents.ts` and
//! `styles/settings.css` draw it. The Agents page is ported: the switch,
//! the program, the flags, the status and the row's remove.
use std::path::PathBuf;

use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, InteractiveElement, IntoElement,
    ParentElement, PathPromptOptions, Stateful, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, px, rgb,
};
use skiff_core::project::AgentInfo;

use crate::{
    Workspace,
    daemon::{AgentEdit, Command},
    tree::rgba_of,
    ui::{Act, CtxMenu, Entry, Item},
};

/// The agents Skiff ships with. Restore defaults brings back any that the person removed.
const DEFAULT_AGENTS: [&str; 8] = [
    "claude", "codex", "gemini", "grok", "opencode", "hermes", "kimi", "pi",
];

/// The open Settings screen.
#[derive(Default)]
pub struct Settings {
    /// The error of the last agent edit, under the table.
    pub error: Option<String>,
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
    pub fn open_settings(&mut self) {
        if self.settings.is_some() {
            return;
        }
        self.menu = None;
        self.ctx = None;
        self.palette = None;
        self.back = (self.keys.clone(), self.current.clone());
        self.leave_modes();
        self.settings = Some(Settings::default());
        // The page shows the agents as skiffd lists them now.
        self.send(Command::Agents(None));
    }

    pub fn close_settings(&mut self) {
        if self.settings.take().is_some() {
            self.keys = self.back.0.clone();
        }
    }

    fn edit_agents(&mut self, edit: AgentEdit) {
        if self.live() {
            return;
        }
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
        if self.live() {
            return;
        }
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                if agent.is_some() {
                    "Program"
                } else {
                    "Add agent…"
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
                            .agents
                            .as_ref()
                            .and_then(|l| l.iter().find(|a| a.id == id))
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

    /// The Flags menu of a row: Ask for approvals or Skip approvals. Other
    /// flags stay in projects.toml and show as a line of the menu.
    fn flags_menu(&mut self, id: &str, at: gpui::Point<gpui::Pixels>) {
        let Some(a) = self
            .agents
            .as_ref()
            .and_then(|l| l.iter().find(|a| a.id == id))
        else {
            return;
        };
        let (_, rest) = split_flags(a);
        let pick = |label: &str, skip: bool| {
            Entry::Item(Item {
                icon: None,
                glyph: false,
                flip: false,
                label: label.to_owned(),
                hint: String::new(),
                key: None,
                danger: false,
                disabled: false,
                act: Act::AgentFlags(id.to_owned(), skip),
            })
        };
        let mut entries = vec![
            pick("Ask for approvals", false),
            pick("Skip approvals", true),
        ];
        if !rest.is_empty() {
            entries.push(Entry::Head(format!("Other flags: {}", rest.join(" "))));
        }
        self.ctx = Some(CtxMenu {
            title: format!("{id} flags"),
            entries,
            at,
            lit: 0,
            pc: self.project_color(None),
        });
    }

    /// A pick in the Flags menu: the command keeps its program and its other flags.
    pub fn set_agent_flags(&mut self, id: &str, skip: bool) {
        let Some(a) = self
            .agents
            .as_ref()
            .and_then(|l| l.iter().find(|a| a.id == id))
        else {
            return;
        };
        let (_, rest) = split_flags(a);
        let mut words = vec![
            a.command
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .to_owned(),
        ];
        words.extend(rest);
        if skip && let Some(flag) = a.skip_approvals.first() {
            words.push(flag.clone());
        }
        let (id, command) = (id.to_owned(), words.join(" "));
        self.edit_agents(AgentEdit::Program(id, command));
    }

    /// A standard small button: a word on a faint fill, 28px high.
    fn small_button(
        &self,
        id: impl Into<gpui::ElementId>,
        word: &'static str,
        go: bool,
    ) -> Stateful<Div> {
        let t = self.tokens;
        let hover = if go {
            rgb(crate::theme::mix(t.text, t.bg, 0.14)).into()
        } else {
            rgba_of(t.text, 0.14)
        };
        div()
            .id(id)
            .h(px(28.))
            .flex_none()
            .flex()
            .items_center()
            .px(px(12.))
            .rounded(px(6.))
            .cursor_pointer()
            .text_size(px(13.))
            .when(go, |d| {
                d.bg(rgb(t.text))
                    .text_color(rgb(t.bg))
                    .font_weight(FontWeight::SEMIBOLD)
            })
            .when(!go, |d| d.bg(t.btn_fill()).text_color(rgb(t.text)))
            .hover(move |s| s.bg(hover))
            .child(word)
    }

    /// One agent: its switch, name, program, flags and status.
    fn agent_row(&self, a: &AgentInfo, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let id = a.id.clone();
        let ink = if a.enabled { t.text } else { t.text_3 };
        let cell = || {
            div()
                .h_full()
                .min_w_0()
                .flex()
                .items_center()
                .border_l_1()
                .border_color(rgb(t.rule))
        };
        // The switch: a 28 by 14 track and an 8px knob.
        let knob = if a.enabled { t.text } else { t.text_dim };
        let toggle_id = id.clone();
        let switch = div()
            .id(gpui::SharedString::from(format!("agent-on:{id}")))
            .w(px(56.))
            .h_full()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .when(a.installed, |d| {
                d.cursor_pointer()
                    .hover(|s| s.bg(t.btn_fill()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_agent(&toggle_id);
                        cx.notify();
                    }))
            })
            .child(
                div()
                    .w(px(28.))
                    .h(px(14.))
                    .flex_none()
                    .relative()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(if a.enabled { t.text } else { t.rule_strong }))
                    .bg(if a.enabled {
                        rgba_of(t.text, 0.25)
                    } else {
                        rgb(t.bg_deep).into()
                    })
                    .child(
                        div()
                            .absolute()
                            .top(px(2.))
                            .left(px(if a.enabled { 16. } else { 2. }))
                            .size(px(8.))
                            .rounded(px(4.))
                            .bg(rgb(knob)),
                    ),
            );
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
        let (skip, rest) = split_flags(a);
        let can_pick = !a.skip_approvals.is_empty() && a.installed;
        let flags_word = if !a.skip_approvals.is_empty() {
            Some(
                if skip {
                    "Skip approvals"
                } else {
                    "Ask for approvals"
                }
                .to_owned(),
            )
        } else if !rest.is_empty() {
            Some(format!(
                "{} flag{}",
                rest.len(),
                if rest.len() == 1 { "" } else { "s" }
            ))
        } else {
            None
        };
        let flags_id = id.clone();
        let remove_id = id.clone();
        let kept = a.used_by.is_some();
        div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(rgb(t.rule))
            .text_color(rgb(ink))
            .child(switch)
            .child(
                cell()
                    .w(px(160.))
                    .flex_none()
                    .px(px(16.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(div().truncate().child(a.id.clone())),
            )
            .child(
                cell()
                    .w(px(300.))
                    .flex_shrink()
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
                    .child(
                        self.small_button(
                            gpui::SharedString::from(format!("agent-prog:{id}")),
                            if a.installed {
                                "Change…"
                            } else {
                                "Choose…"
                            },
                            false,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.pick_program(Some(change_id.clone()), cx);
                            cx.notify();
                        })),
                    ),
            )
            .child(
                cell().flex_1().child(match flags_word {
                    None => div().into_any_element(),
                    Some(word) => div()
                        .id(gpui::SharedString::from(format!("agent-flags:{id}")))
                        .flex_1()
                        .h_full()
                        .p(px(4.))
                        .child(
                            div()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .pl(px(12.))
                                .pr(px(11.))
                                .rounded(px(6.))
                                .text_size(px(13.))
                                .when(!can_pick, |d| d.text_color(rgb(t.text_3)))
                                .when(can_pick, |d| d.hover(|s| s.bg(t.btn_fill())))
                                .child(div().truncate().child(word))
                                .when(can_pick, |d| {
                                    d.child(
                                        gpui::svg()
                                            .path(crate::icons::path("pick"))
                                            .w(px(10.))
                                            .h(px(5.))
                                            .flex_none()
                                            .text_color(rgb(t.text_3)),
                                    )
                                }),
                        )
                        .when(can_pick, |d| {
                            d.cursor_pointer().on_click(cx.listener(
                                move |this, e: &ClickEvent, _, cx| {
                                    this.flags_menu(&flags_id, e.position());
                                    cx.notify();
                                },
                            ))
                        })
                        .into_any_element(),
                }),
            )
            .child(
                cell().flex_1().child(
                    // The padding is inside the cell, so both end columns take equal room.
                    div()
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
                            "Installed"
                        } else {
                            "Not found"
                        })
                        .child(div().flex_1())
                        .child(
                            // − takes away an agent that nothing starts.
                            div()
                                .id(gpui::SharedString::from(format!("agent-rm:{id}")))
                                .size(px(28.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(6.))
                                .text_size(px(14.))
                                .text_color(rgb(t.text_3))
                                .when(kept, |d| d.opacity(0.4))
                                .when(!kept, |d| {
                                    d.cursor_pointer()
                                        .hover(|s| s.bg(t.btn_fill()).text_color(rgb(t.text)))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.edit_agents(AgentEdit::Remove(remove_id.clone()));
                                            cx.notify();
                                        }))
                                })
                                .child("−"),
                        ),
                ),
            )
            .into_any_element()
    }

    pub fn settings_view(&self, _: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.tokens;
        let settings = self.settings.as_ref()?;
        let agents: &[AgentInfo] = self.agents.as_deref().unwrap_or_default();
        let on = agents.iter().filter(|a| a.enabled).count();
        let band = |words: String| {
            div()
                .h(px(40.))
                .flex_none()
                .flex()
                .items_center()
                .px(px(16.))
                .bg(rgb(t.head))
                .border_b_1()
                .border_color(rgb(t.rule))
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(t.text_3))
                .child(div().truncate().child(words))
        };
        let nav = div()
            .w(px(284.))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(t.item))
            .border_r_1()
            .border_color(rgb(t.rule))
            .child(
                div()
                    .h(px(40.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(px(16.))
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .text_size(px(13.))
                    .font_weight(FontWeight::BOLD)
                    .child("Settings"),
            )
            .child(band(if self.host.is_empty() {
                "This computer".to_owned()
            } else {
                format!("This computer ({})", self.host)
            }))
            .child(
                // The current page: the selection mark, as in the tree.
                div()
                    .h(px(40.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .pl(px(14.))
                    .pr(px(16.))
                    .border_l_2()
                    .border_color(rgb(t.sel_bar))
                    .bg(t.row_sel())
                    .text_size(px(13.))
                    .child(div().flex_1().child("Agents"))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.))
                            .text_color(rgb(t.text_3))
                            .child(format!("{on} of {}", agents.len())),
                    ),
            )
            .child(div().h(px(1.)).flex_none().bg(rgb(t.rule)));
        let restore = DEFAULT_AGENTS
            .iter()
            .any(|d| !agents.iter().any(|a| a.id == *d));
        let head = div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(12.))
            .pr(px(12.))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Agents"),
            )
            .child(div().flex_1())
            .when(restore && !self.live(), |d| {
                d.child(
                    self.small_button("agents-restore", "Restore defaults", false)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.edit_agents(AgentEdit::Restore);
                            cx.notify();
                        })),
                )
            })
            .when(!self.live(), |d| {
                d.child(
                    self.small_button("agents-add", "Add agent…", true)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pick_program(None, cx);
                            cx.notify();
                        })),
                )
            })
            .child(
                // The Esc keycap at the right of the head closes Settings.
                div()
                    .id("set-x")
                    .ml(px(4.))
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(t.rule_strong))
                    .font_family("JetBrains Mono")
                    .text_size(px(11.))
                    .text_color(rgb(t.text_2))
                    .cursor_pointer()
                    .hover(|s| s.border_color(rgb(t.text_3)).text_color(rgb(t.text)))
                    .child("Esc")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_settings();
                        cx.notify();
                    })),
            );
        let col = |words: &'static str| {
            div()
                .h_full()
                .min_w_0()
                .flex()
                .items_center()
                .border_l_1()
                .border_color(rgb(t.rule))
                .child(div().px(px(12.)).child(words))
        };
        let cols = div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(rgb(t.rule))
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(t.text_3))
            .child(div().w(px(56.)).flex_none())
            .child(col("Agent").w(px(160.)).flex_none())
            .child(col("Program").w(px(300.)).flex_shrink())
            .child(col("Flags").flex_1())
            .child(col("Status").flex_1());
        let mut main = div()
            .id("set-main")
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .child(head)
            .child(cols)
            .children(agents.iter().map(|a| self.agent_row(a, cx)));
        if let Some(e) = &settings.error {
            main = main.child(
                div()
                    .flex_none()
                    .px(px(12.))
                    .py(px(11.))
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .bg(rgb(crate::theme::mix(t.bg, t.error, 0.14)))
                    .text_size(px(12.))
                    .text_color(rgb(t.error_text))
                    .child(e.clone()),
            );
        }
        Some(
            div()
                .id("settings")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .bg(rgb(t.bg))
                .child(nav)
                .child(main)
                .into_any_element(),
        )
    }
}
