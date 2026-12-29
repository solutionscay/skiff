//! Settings › Usage, as `appearance/usagePage.ts` draws it: one band for
//! each installed agent, in Settings › Agents order, and one row for each
//! limit its last read returned. Every number is percent used.
use std::time::Duration;

use gpui::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement, Styled, Window, div,
    prelude::FluentBuilder, px, relative, rgb, svg,
};
use skiff_client::host::{data, local::HostSelection};
use skiff_core::project::AgentInfo;
use skiff_host_api::{AgentUsage, Capability, HostId, UsageRefresh, UsageWindow};

use super::{
    Tab,
    files::{clock_time, local, now_ms},
    kit::{Btn, Col},
};
use crate::{Workspace, daemon::Command, icons};

/// Limit, Used, Resets.
const COLS: [Col; 3] = [Col::W(280.), Col::Grow, Col::W(380.)];

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// The Host has no agent_usage capability.
const UNAVAILABLE: &str = "This Host does not offer agent usage. Its Skiff is older than this app, or its skiff-host does not run: use Update Skiff… on that Host in Settings › Hosts.";

#[derive(Default)]
pub struct State {
    /// Only an answered snapshot can tell us which agents have no reader.
    reads: Option<Vec<AgentUsage>>,
    unavailable: bool,
    error: Option<String>,
    /// Closing Settings or asking again cancels the previous poll.
    poll: Option<gpui::Task<()>>,
}

/// Keep the identity-checked connection for the next snapshot. A missing
/// service or capability gives the same refusal as the desktop Usage page.
async fn snapshot(
    selection: &HostSelection,
    host: &HostId,
    plane: &mut Option<data::DataPlane>,
    refresh: UsageRefresh,
) -> Result<Option<Vec<AgentUsage>>, String> {
    if plane.as_ref().is_none_or(|p| p.connection().is_closed()) {
        *plane = match selection.connect_data(host).await {
            Ok(link) => Some(link),
            Err(e) if e.is::<data::DataError>() => return Ok(None),
            Err(e) => {
                return Err(match e.downcast::<skiff_host_api::Error>() {
                    Ok(e) => data::message(e),
                    Err(e) => e.to_string(),
                });
            }
        };
    }
    let Some(link) = plane else { return Ok(None) };
    let c = link.connection();
    if c.hello().require(&Capability::agent_usage()).is_err() {
        return Ok(None);
    }
    data::usage_read(&c, refresh)
        .await
        .map(Some)
        .map_err(data::message)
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
fn window_name(w: &UsageWindow) -> String {
    if w.credits {
        format!("{} credits", span_name(w.minutes))
    } else {
        span_name(w.minutes)
    }
}

/// The share of the window that has gone, 0 to 1. `None`: no reset time.
fn pace(w: &UsageWindow, now: u64) -> Option<f32> {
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
    pub fn open_usage(&mut self, shown: bool, cx: &mut Context<Self>) {
        if shown {
            self.send(Command::Agents(None));
            self.read_usage(UsageRefresh::Stale, cx);
        } else {
            // The navigation count needs only the Host's existing snapshot.
            self.read_usage(UsageRefresh::None, cx);
        }
    }

    fn read_usage(&mut self, mut refresh: UsageRefresh, cx: &mut Context<Self>) {
        if self.remote() {
            return;
        }
        let Some(s) = &mut self.settings else { return };
        let Some(host) = self.connection.identity.clone() else {
            s.usage = State {
                unavailable: true,
                ..Default::default()
            };
            return;
        };
        let route = self.hosts.generation;
        let rt = self.rt.clone();
        let selection = HostSelection::new(
            skiff_core::state::socket(),
            skiff_core::config::config_path().with_file_name("local-host-id"),
        );
        s.usage.poll = Some(cx.spawn(async move |this, cx| {
            let mut plane = None;
            loop {
                let next = selection.clone();
                let id = host.clone();
                let ask = rt.spawn(async move {
                    let result = snapshot(&next, &id, &mut plane, refresh).await;
                    (plane, result)
                });
                let answer;
                (plane, answer) = ask.await.unwrap_or_else(|e| (None, Err(e.to_string())));
                let Ok(Some(delay)) = this.update(cx, |view, cx| {
                    if view.hosts.generation != route || view.hosts.down || view.remote() {
                        return None;
                    }
                    let s = view.settings.as_mut()?;
                    let st = &mut s.usage;
                    match answer {
                        Ok(reads) => {
                            st.unavailable = reads.is_none();
                            st.reads = reads;
                            st.error = None;
                        }
                        Err(e) => {
                            st.unavailable = false;
                            st.error = Some(e);
                        }
                    }
                    cx.notify();
                    let busy = st.reads.iter().flatten().any(|a| a.reading);
                    (s.tab == Tab::Usage).then_some(if busy { 1 } else { 10 })
                }) else {
                    break;
                };
                cx.background_executor()
                    .timer(Duration::from_secs(delay))
                    .await;
                if !matches!(
                    this.update(cx, |v, _| {
                        v.hosts.generation == route
                            && !v.hosts.down
                            && !v.remote()
                            && v.settings.as_ref().is_some_and(|s| s.tab == Tab::Usage)
                    }),
                    Ok(true)
                ) {
                    break;
                }
                refresh = UsageRefresh::None;
            }
        }));
    }

    /// The page has no field.
    pub fn commit_usage(&mut self, _key: &str, _text: &str, _cx: &mut Context<Self>) {}

    /// The page has no picker.
    pub fn pick_usage(&mut self, _key: &str, _value: &str, _cx: &mut Context<Self>) {}

    /// The count on the page's tab: "4 of 6", agents with a reader of installed agents.
    pub fn count_usage(&self) -> String {
        if self.remote() {
            return String::new();
        }
        let Some(reads) = self.settings.as_ref().and_then(|s| s.usage.reads.as_ref()) else {
            return String::new();
        };
        let agents = self.agents.as_deref().unwrap_or_default();
        let shown = agents.iter().filter(|a| a.installed).count();
        if shown == 0 {
            return String::new();
        }
        let on = agents
            .iter()
            .filter(|a| a.installed && reads.iter().any(|r| r.agent == a.id))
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
    fn usage_window(&self, w: &UsageWindow, now: u64) -> AnyElement {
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
        let reads = self.settings.as_ref().and_then(|s| s.usage.reads.as_ref());
        let Some(u) = reads.and_then(|list| list.iter().find(|r| r.agent == a.id)) else {
            // No reader: the note. A reader with no answer yet: the band alone.
            let band = self.usage_band(a, name, String::new());
            return if reads.is_none() {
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
        if let Some(error) = &u.error {
            rows.push(self.set_error(&format!(
                "Read failed at {}: {}",
                clock_time(error.at),
                error.message
            )));
        }
        if u.read_at.is_none() {
            if u.reading {
                rows.push(self.usage_note("Reading…".to_owned()));
            }
        } else if u.windows.is_empty() {
            rows.push(self.usage_note("No limits in the last read.".to_owned()));
        }
        rows.extend(u.windows.iter().map(|w| self.usage_window(w, now)));
        if let Some(credits) = &u.credits {
            let value = if credits.unlimited {
                "Unlimited".to_owned()
            } else {
                whole(credits.balance.unwrap_or(0.))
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
        let read = self.set_btn(
            "usage-read",
            "Read now",
            Btn::Std,
            Some(Self::press(cx, |this, _, _, cx| {
                this.read_usage(UsageRefresh::All, cx);
            })),
            cx,
        );
        let mut rows = vec![self.set_head("Usage", vec![read.into_any_element()], cx)];
        if self.settings.as_ref().is_some_and(|s| s.usage.unavailable) {
            rows.push(self.set_note(UNAVAILABLE));
            return rows;
        }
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
