//! Settings › Usage, as `appearance/usagePage.ts` draws it: one band for
//! each installed agent, in Settings › Agents order, and one row for each
//! limit its last read returned. Every number is percent used.
use crate::i18n;
use std::time::Duration;

use gpui::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement, Styled, Window, div,
    prelude::FluentBuilder, px, relative, rgb, svg,
};
use skiff_client::host::data;
use skiff_core::project::AgentInfo;
use skiff_host_api::{AgentUsage, Capability, UsageRefresh, UsageWindow};

use super::{
    Tab,
    files::{clock_time, local, now_ms},
    kit::{Btn, Col},
    page_width,
};
use crate::{Workspace, daemon::Command, icons, local_host::LocalHost};

/// Limit, Used, Resets for a page `width` px wide. From 940px the columns are
/// the 280px and 380px of `.u-page .set-row`. Under it Limit and Resets give
/// room, so the meter keeps its bar and its number.
fn columns(width: f32) -> [Col; 3] {
    let limit = (width * 0.3).clamp(120., 280.);
    let resets = (width - 560.).clamp(190., 380.);
    [Col::W(limit), Col::Grow, Col::W(resets)]
}


/// The Host has no agent_usage capability.

#[derive(Default)]
pub struct State {
    /// Only an answered snapshot can tell us which agents have no reader.
    reads: Option<Vec<AgentUsage>>,
    unavailable: bool,
    error: Option<String>,
    /// Closing Settings or asking again cancels the previous poll.
    poll: Option<gpui::Task<()>>,
}

/// Where the page reads: this computer's skiff-host, or the shown remote
/// Host's connection. The Host runs the reads; this computer runs none for it.
#[derive(Clone)]
enum Source {
    Local(std::sync::Arc<LocalHost>),
    Remote(std::sync::Arc<skiff_client::host::HostConnection>),
}

async fn snapshot(
    source: &Source,
    refresh: UsageRefresh,
) -> Result<Option<Vec<AgentUsage>>, String> {
    let (c, local) = match source {
        Source::Local(local) => (local.connection().await?, Some(local)),
        Source::Remote(c) => (c.clone(), None),
    };
    if c.hello().require(&Capability::agent_usage()).is_err() {
        return Ok(None);
    }
    let answer = data::usage_read(&c, refresh).await;
    if let Some(local) = local
        && !local.current(&c).await
    {
        return Err(
            i18n::tr("gpui.serviceChanged")
                .into(),
        );
    }
    answer.map(Some).map_err(data::message)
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

/// The window's name from its length: "5-hour", "Daily", "Weekly".
fn span_name(minutes: u32) -> String {
    match minutes {
        1440 => i18n::tr("usage.span.daily").to_owned(),
        10080 => i18n::tr("usage.span.weekly").to_owned(),
        m if m % 1440 == 0 => i18n::arg("usage.span.days", "n", m / 1440),
        m if m % 60 == 0 => i18n::arg("usage.span.hours", "n", m / 60),
        m => i18n::arg("usage.span.minutes", "n", &m),
    }
}

/// The Limit column's name, without the group: "Weekly", "Weekly credits".
fn window_name(w: &UsageWindow) -> String {
    if w.credits {
        i18n::arg("usage.credits", "span", &span_name(w.minutes))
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
    format!("{} {}", i18n::weekday(local(ms).wday, false), clock_time(ms))
}

/// The time to a reset: "in 1 d 4 h", "in 21 h", "in 12 min".
fn countdown(ms: u64, now: u64) -> String {
    let min = ((ms as f64 - now as f64) / 60_000.).round().max(0.) as u64;
    let (d, h) = (min / 1440, (min % 1440) / 60);
    if d > 0 {
        i18n::fill(i18n::tr("usage.in.days"), &[("d", &d.to_string()), ("h", &h.to_string())])
    } else if h > 0 {
        i18n::arg("usage.in.hours", "h", &h)
    } else {
        i18n::arg("usage.in.minutes", "m", &min)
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
        let remote = self.remote();
        let source = if remote {
            self.host_data().map(Source::Remote)
        } else {
            self.connection.local_host.clone().map(Source::Local)
        };
        let Some(s) = &mut self.settings else { return };
        let Some(local) = source else {
            s.usage = State {
                unavailable: true,
                ..Default::default()
            };
            return;
        };
        let route = self.hosts.generation;
        let rt = self.rt.clone();
        s.usage.poll = Some(cx.spawn(async move |this, cx| {
            loop {
                let local = local.clone();
                let answer = rt
                    .spawn(async move { snapshot(&local, refresh).await })
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()));
                let Ok(Some(delay)) = this.update(cx, |view, cx| {
                    if view.hosts.generation != route || view.hosts.down || view.remote() != remote {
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
                            && v.remote() == remote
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
        i18n::fill(i18n::tr("settings.ofCount"), &[("on", &on.to_string()), ("all", &shown.to_string())])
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

    /// `.u-band`: the agent's icon and product name, then its plan and read time.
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
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(t.text))
                    .child(name.to_owned()),
            )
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
    fn usage_window(&self, w: &UsageWindow, cols: &[Col; 3], now: u64) -> AnyElement {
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
            .min_w_0()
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
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .text_size(px(12.))
            .text_color(rgb(t.text_2))
            .whitespace_nowrap()
            .map(|d| match w.resets_at {
                Some(at) if live => d.child(div().flex_none().child(reset_clock(at))).child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(t.text_3))
                        .child(countdown(at, now)),
                ),
                _ => d.child(dash()),
            })
            .into_any_element();
        self.set_row(cols, vec![name, meter, resets])
            .into_any_element()
    }

    /// The band, then the error, the windows and the credits.
    fn usage_agent(&self, a: &AgentInfo, cols: &[Col; 3], now: u64) -> Vec<AnyElement> {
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
                    self.usage_note(i18n::arg("usage.noSource", "name", &name)),
                ]
            };
        };
        let right = u
            .plan
            .clone()
            .into_iter()
            .chain(u.read_at.map(|at| i18n::arg("usage.readAt", "time", &clock_time(at))))
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let mut rows = vec![self.usage_band(a, name, right)];
        if let Some(error) = &u.error {
            rows.push(self.set_error(&i18n::fill(i18n::tr("usage.failed"), &[("time", &(clock_time(error.at)).to_string()), ("message", &(error.message).to_string())])));
        }
        if u.read_at.is_none() {
            if u.reading {
                rows.push(self.usage_note(i18n::tr("usage.reading").to_owned()));
            }
        } else if u.windows.is_empty() {
            rows.push(self.usage_note(i18n::tr("usage.noWindows").to_owned()));
        }
        rows.extend(u.windows.iter().map(|w| self.usage_window(w, cols, now)));
        if let Some(credits) = &u.credits {
            let value = if credits.unlimited {
                i18n::tr("usage.unlimited").to_owned()
            } else {
                whole(credits.balance.unwrap_or(0.))
            };
            rows.push(
                self.set_row(
                    cols,
                    vec![
                        self.cell_text(i18n::tr("usage.creditsRow")),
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
    pub fn page_usage(&self, window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let read = self.set_btn(
            "usage-read",
            i18n::tr("usage.readNow"),
            Btn::Std,
            Some(Self::press(cx, |this, _, _, cx| {
                this.read_usage(UsageRefresh::All, cx);
            })),
            cx,
        );
        let mut rows = vec![self.set_head(i18n::tr("settings.tab.usage"), vec![read.into_any_element()], cx)];
        if self.settings.as_ref().is_some_and(|s| s.usage.unavailable) {
            rows.push(self.set_note(i18n::local(
                "This Host does not offer agent usage. Its Skiff is older than this app, or its skiff-host does not run: use Update Skiff… on that Host in Settings › Hosts.",
                "Este Host no ofrece datos de uso de agentes. Su versión de Skiff es anterior o skiff-host no está en ejecución. Usa Actualizar Skiff… en Ajustes › Hosts para ese Host.",
                "此 Host 不提供代理用量。其 Skiff 版本较旧，或 skiff-host 未运行。请在设置 › Host 中为该 Host 选择“更新 Skiff…”。",
            )));
            return rows;
        }
        if let Some(e) = self
            .settings
            .as_ref()
            .and_then(|s| s.usage.error.as_deref())
        {
            rows.push(self.set_error(e));
        }
        let cols = columns(page_width(window));
        rows.push(self.set_cols(&[(cols[0], i18n::tr("usage.col.limit")), (cols[1], i18n::tr("usage.col.used")), (cols[2], i18n::tr("usage.col.resets"))]));
        let now = now_ms();
        // Not installed: not shown, as Settings › Agents "Not found".
        for a in self.agents.iter().flatten().filter(|a| a.installed) {
            rows.extend(self.usage_agent(a, &cols, now));
        }
        rows
    }
}
