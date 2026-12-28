//! Settings › Usage, as `appearance/usagePage.ts` draws it: one band for
//! each installed agent, in Settings › Agents order, and one row for each
//! limit its last read returned. Every number is percent used.
//!
//! The reads come from the Host service (`agent_usage@1`). This client has
//! no link to that service: `usage_answer` takes an answer when it has one.
//! Until then the page shows each agent, and which agents have no usage command.
use gpui::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement, Styled, Window, div,
    prelude::FluentBuilder, px, relative, rgb, svg,
};
use skiff_core::project::AgentInfo;

use super::{
    files::{clock_time, local, now_ms},
    kit::Col,
};
use crate::{Workspace, daemon::Command, icons};

/// The agents with a usage reader on a Host, by Settings › Agents id.
const READERS: [&str; 4] = ["claude", "codex", "gemini", "grok"];

/// Limit, Used, Resets.
const COLS: [Col; 3] = [Col::W(280.), Col::Grow, Col::W(380.)];

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// One limit window of a read.
#[allow(dead_code)]
pub struct Limit {
    /// The vendor's group or model name. `None`: the agent's main limit.
    pub group: Option<String>,
    /// The window's length: 300 is 5 hours, 10080 a week.
    pub minutes: u32,
    /// A credit window, not a request limit.
    pub credits: bool,
    /// Percent used, 0 to 100.
    pub used: u8,
    /// Unix ms. `None`: the source gives no reset time.
    pub resets_at: Option<u64>,
    /// The percent used from which the window is near its limit.
    pub threshold: u8,
}

/// One agent with a usage reader, as its last read left it.
#[allow(dead_code)]
pub struct Read {
    pub agent: String,
    pub plan: Option<String>,
    /// Unix ms of the last read that worked.
    pub read_at: Option<u64>,
    pub windows: Vec<Limit>,
    /// The credit balance, and whether it is unlimited.
    pub credits: Option<(Option<f64>, bool)>,
    /// The last read failed: when, and why.
    pub error: Option<(u64, String)>,
    /// A read runs now.
    pub reading: bool,
}

/// What the page keeps while Settings is open.
#[derive(Default)]
pub struct State {
    /// Each agent with a reader. Empty until the first answer.
    reads: Vec<Read>,
    /// The Host answered: an agent that `reads` does not list has no reader there.
    answered: bool,
    /// The last ask failed: its error.
    error: Option<String>,
}

/// The product names. A custom agent keeps its Settings › Agents name.
fn product_name(id: &str) -> &str {
    match id {
        "claude" => "Claude Code",
        "codex" => "Codex",
        "gemini" => "Antigravity",
        "grok" => "Grok",
        "opencode" => "OpenCode",
        "copilot" => "Copilot",
        "hermes" => "Hermes",
        "kimi" => "Kimi",
        other => other,
    }
}

/// The program of an agent's command line, as the band shows it: "claude".
fn program(a: &AgentInfo) -> &str {
    a.command
        .split_whitespace()
        .next()
        .and_then(|word| word.rsplit('/').next())
        .filter(|base| !base.is_empty())
        .unwrap_or(&a.id)
}

/// The window's name from its length: "5-hour", "Daily", "Weekly".
fn span_name(minutes: u32) -> String {
    match minutes {
        1440 => "Daily".to_owned(),
        10080 => "Weekly".to_owned(),
        m if m % 1440 == 0 => format!("{}-day", m / 1440),
        m if m % 60 == 0 => format!("{}-hour", m / 60),
        m => format!("{m}-minute"),
    }
}

/// The Limit column's name, without the group: "Weekly", "Weekly credits".
fn window_name(w: &Limit) -> String {
    if w.credits {
        format!("{} credits", span_name(w.minutes))
    } else {
        span_name(w.minutes)
    }
}

/// The share of the window that has gone, 0 to 1. `None`: no reset time.
fn pace(w: &Limit, now: u64) -> Option<f32> {
    let resets = w.resets_at?;
    if w.minutes == 0 {
        return None;
    }
    let length = f64::from(w.minutes) * 60_000.;
    let gone = (now as f64 - (resets as f64 - length)) / length;
    Some(gone.clamp(0., 1.) as f32)
}

/// The clock time of a reset: "Wed 2:05 PM".
fn reset_clock(ms: u64) -> String {
    format!("{} {}", WEEKDAYS[local(ms).wday], clock_time(ms))
}

/// The time to a reset: "in 1 d 4 h", "in 21 h", "in 12 min".
fn countdown(ms: u64, now: u64) -> String {
    let min = ((ms as f64 - now as f64) / 60_000.).round().max(0.) as u64;
    let (d, h) = (min / 1440, (min % 1440) / 60);
    if d > 0 {
        format!("in {d} d {h} h")
    } else if h > 0 {
        format!("in {h} h")
    } else {
        format!("in {min} min")
    }
}

/// A whole number with a comma between each three digits: "12,500".
fn whole(n: f64) -> String {
    let digits = (n.round().abs() as u64).to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if n.round() < 0. {
        out.insert(0, '-');
    }
    out
}

impl Workspace {
    /// The page reads the agents as skiffd lists them now.
    pub fn open_usage(&mut self, shown: bool, _: &mut Context<Self>) {
        if shown {
            self.send(Command::Agents(None));
        }
    }

    /// An answer of the Host service to a usage read, or why the ask failed.
    #[allow(dead_code)]
    pub fn usage_answer(&mut self, answer: Result<Vec<Read>, String>) {
        let Some(s) = &mut self.settings else { return };
        match answer {
            Ok(reads) => {
                s.usage.reads = reads;
                s.usage.answered = true;
                s.usage.error = None;
            }
            Err(e) => s.usage.error = Some(e),
        }
    }

    /// The page has no field.
    pub fn commit_usage(&mut self, _key: &str, _text: &str, _cx: &mut Context<Self>) {}

    /// The page has no picker.
    pub fn pick_usage(&mut self, _key: &str, _value: &str, _cx: &mut Context<Self>) {}

    /// The agent has a usage reader: the Host's answer says so, else the list of readers.
    fn usage_reader(&self, id: &str) -> bool {
        match self.settings.as_ref().map(|s| &s.usage) {
            Some(st) if st.answered => st.reads.iter().any(|r| r.agent == id),
            _ => READERS.contains(&id),
        }
    }

    /// The count on the page's tab: "4 of 6", agents with a reader of installed agents.
    pub fn count_usage(&self) -> String {
        let agents = self.agents.as_deref().unwrap_or_default();
        let shown = agents.iter().filter(|a| a.installed).count();
        if shown == 0 {
            return String::new();
        }
        let on = agents
            .iter()
            .filter(|a| a.installed && self.usage_reader(&a.id))
            .count();
        format!("{on} of {shown}")
    }

    /// `.set-row.note`: one dim line under a band.
    fn usage_note(&self, text: String) -> AnyElement {
        let t = self.tokens;
        div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .px(px(12.))
            .border_b_1()
            .border_color(rgb(t.rule))
            .text_size(px(12.))
            .text_color(rgb(t.text_dim))
            .child(div().truncate().child(text))
            .into_any_element()
    }

    /// `.u-band`: the agent's icon, product name and program, then its plan and read time.
    fn usage_band(&self, a: &AgentInfo, name: &str, right: String) -> AnyElement {
        let t = self.tokens;
        let kind = icons::agent_id_kind(&a.id, &a.command);
        div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .bg(rgb(t.head))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                svg()
                    .path(icons::path(kind))
                    .size(px(14.))
                    .flex_none()
                    .text_color(rgb(t.ink(icons::agent_color(kind)))),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(t.text))
                    .child(name.to_owned()),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family("JetBrains Mono")
                    .text_size(px(11.))
                    .text_color(rgb(t.text_dim))
                    .child(program(a).to_owned()),
            )
            .child(div().flex_1())
            .when(!right.is_empty(), |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(rgb(t.text_3))
                        .whitespace_nowrap()
                        .child(right),
                )
            })
            .into_any_element()
    }

    /// Limit · Used · Resets. A window whose reset time has passed shows no number.
    fn usage_window(&self, w: &Limit, now: u64) -> AnyElement {
        let t = self.tokens;
        let name = div()
            .min_w_0()
            .flex()
            .items_center()
            .px(px(12.))
            .text_size(px(13.))
            .when_some(w.group.clone(), |d, group| {
                d.child(
                    div()
                        .flex_none()
                        .mr(px(6.))
                        .text_color(rgb(t.text_3))
                        .child(group),
                )
            })
            .child(div().min_w_0().truncate().child(window_name(w)))
            .into_any_element();
        // The values hold until the window's reset time.
        let live = w.resets_at.is_none_or(|at| at > now);
        let (limit, near) = (w.used >= 100, w.used >= w.threshold);
        let bar = div()
            .relative()
            .flex_1()
            .h(px(6.))
            .bg(rgb(t.bg_raised))
            .border_1()
            .border_color(rgb(t.rule))
            .when(live, |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(relative(f32::from(w.used.min(100)) / 100.))
                        .bg(rgb(if limit {
                            t.error
                        } else if near {
                            t.waiting
                        } else {
                            t.text_3
                        })),
                )
                // The share of the window that has gone.
                .when_some(pace(w, now), |d, gone| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(-5.))
                            .bottom(px(-5.))
                            .left(relative(gone))
                            .w(px(1.))
                            .bg(rgb(t.text)),
                    )
                })
            });
        let pct = div()
            .w(px(44.))
            .flex_none()
            .flex()
            .justify_end()
            .font_family("JetBrains Mono")
            .text_size(px(12.))
            .text_color(rgb(if !live {
                t.text_2
            } else if limit {
                t.error_text
            } else if near {
                t.waiting_text
            } else {
                t.text_2
            }))
            .when(live && limit, |d| d.font_weight(FontWeight::BOLD))
            .when(live, |d| d.child(format!("{}%", w.used)));
        let meter = div()
            .size_full()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(12.))
            .child(bar)
            .child(pct)
            .into_any_element();
        let dash = || div().text_color(rgb(t.text_3)).child("–");
        let resets = div()
            .size_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .text_size(px(12.))
            .text_color(rgb(t.text_2))
            .whitespace_nowrap()
            .map(|d| match w.resets_at {
                Some(at) if live => d
                    .child(reset_clock(at))
                    .child(div().text_color(rgb(t.text_3)).child(countdown(at, now))),
                _ => d.child(dash()),
            })
            .into_any_element();
        self.set_row(&COLS, vec![name, meter, resets])
            .into_any_element()
    }

    /// The band, then the error, the windows and the credits.
    fn usage_agent(&self, a: &AgentInfo, now: u64) -> Vec<AnyElement> {
        let t = self.tokens;
        let name = if a.custom {
            a.id.as_str()
        } else {
            product_name(&a.id)
        };
        let st = self.settings.as_ref().map(|s| &s.usage);
        let Some(u) = st.and_then(|st| st.reads.iter().find(|r| r.agent == a.id)) else {
            // No reader: the note. A reader with no answer yet: the band alone.
            let band = self.usage_band(a, name, String::new());
            return if self.usage_reader(&a.id) {
                vec![band]
            } else {
                vec![
                    band,
                    self.usage_note(format!("No usage read. {name} has no usage command.")),
                ]
            };
        };
        let right = u
            .plan
            .clone()
            .into_iter()
            .chain(u.read_at.map(|at| format!("read {}", clock_time(at))))
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let mut rows = vec![self.usage_band(a, name, right)];
        if let Some((at, message)) = &u.error {
            rows.push(self.set_error(&format!("Read failed at {}: {message}", clock_time(*at))));
        }
        if u.read_at.is_none() {
            if u.reading {
                rows.push(self.usage_note("Reading…".to_owned()));
            }
        } else if u.windows.is_empty() {
            rows.push(self.usage_note("No limits in the last read.".to_owned()));
        }
        rows.extend(u.windows.iter().map(|w| self.usage_window(w, now)));
        if let Some((balance, unlimited)) = &u.credits {
            let value = if *unlimited {
                "Unlimited".to_owned()
            } else {
                whole(balance.unwrap_or(0.))
            };
            rows.push(
                self.set_row(
                    &COLS,
                    vec![
                        self.cell_text("Credits"),
                        div()
                            .px(px(12.))
                            .truncate()
                            .font_family("JetBrains Mono")
                            .text_size(px(12.))
                            .text_color(rgb(t.text_2))
                            .child(value)
                            .into_any_element(),
                        self.cell_none(),
                    ],
                )
                .into_any_element(),
            );
        }
        rows
    }

    /// The page: its head, the column heads, then each installed agent.
    pub fn page_usage(&self, _window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut rows = vec![self.set_head("Usage", Vec::new(), cx)];
        if let Some(e) = self
            .settings
            .as_ref()
            .and_then(|s| s.usage.error.as_deref())
        {
            rows.push(self.set_error(e));
        }
        rows.push(self.set_cols(&[(COLS[0], "Limit"), (COLS[1], "Used"), (COLS[2], "Resets")]));
        let now = now_ms();
        // Not installed: not shown, as Settings › Agents "Not found".
        for a in self.agents.iter().flatten().filter(|a| a.installed) {
            rows.extend(self.usage_agent(a, now));
        }
        rows
    }
}
