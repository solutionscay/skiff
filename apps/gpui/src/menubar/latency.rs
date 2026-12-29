//! diagnostics/latency.ts for the native terminal. Keep timings in this
//! window only. Never retain key values or terminal contents.
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    fmt::Write,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crate::{
    Workspace,
    i18n::{local, tn, tr},
    tree::rgba_of,
};
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    Styled, base::Button, div, px, rgb,
};
use skiff_core::protocol::EchoTimes;

const LIMIT: usize = 20_000;
const TIMEOUT: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct Latency {
    start: Option<SystemTime>,
    running: bool,
    route: u64,
    streams: HashMap<String, Stream>,
    rows: VecDeque<Row>,
    dirty: bool,
    hud: RefCell<Option<Hud>>,
}

struct Hud {
    route: u64,
    id: String,
    at: Instant,
    last: Option<f64>,
    label: String,
    detail: String,
}

#[derive(Default)]
struct Stream {
    last: Option<Instant>,
    pending: VecDeque<Pending>,
}

struct Pending {
    sent: Instant,
    wall: u128,
    row: Row,
    parsed: Option<Instant>,
}

#[derive(Default)]
struct Row {
    route: u64,
    id: String,
    busy: bool,
    echo: Option<f64>,
    split: Option<[f64; 3]>,
    parse: Option<f64>,
    render: Option<f64>,
    total: Option<f64>,
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.
}

fn percentile(sorted: &[f64], pct: usize) -> f64 {
    sorted[sorted.len() * pct / 100]
}

impl Latency {
    pub fn running(&self) -> bool {
        self.running
    }
    pub fn has_report(&self) -> bool {
        !self.rows.is_empty()
    }

    pub fn toggle(&mut self) {
        if self.running {
            self.tick();
            self.running = false;
            self.streams.clear();
        } else {
            *self = Self {
                start: Some(SystemTime::now()),
                running: true,
                ..Self::default()
            };
        }
    }

    fn stream(&mut self, route: u64, id: &str) -> &mut Stream {
        if route != self.route {
            self.streams.clear();
            self.route = route;
        }
        if !self.streams.contains_key(id) {
            self.streams.insert(id.to_owned(), Stream::default());
        }
        self.streams.get_mut(id).unwrap()
    }

    pub fn sent(&mut self, route: u64, id: &str, at: Instant) {
        let stream = self.stream(route, id);
        let busy = stream
            .last
            .is_some_and(|t| at.duration_since(t) < Duration::from_millis(250));
        stream.pending.push_back(Pending {
            sent: at,
            wall: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_micros()
                .saturating_sub(at.elapsed().as_micros()),
            row: Row {
                route,
                id: id.to_owned(),
                busy,
                ..Row::default()
            },
            parsed: None,
        });
    }

    pub fn output(&mut self, route: u64, id: &str, at: Instant, times: Option<EchoTimes>) {
        let parsed = Instant::now();
        let stream = self.stream(route, id);
        stream.last = Some(at);
        for p in stream
            .pending
            .iter_mut()
            .rev()
            .take_while(|p| p.parsed.is_none())
        {
            let elapsed = at.duration_since(p.sent);
            if elapsed >= TIMEOUT {
                break;
            }
            let echo = ms(elapsed);
            p.row.echo = Some(echo);
            p.row.split = times.as_ref().map(|t| {
                let program = (t.read.saturating_sub(t.wrote) as f64 / 1000.).min(echo);
                let rest = echo - program;
                let input = ((t.wrote as u128).saturating_sub(p.wall) as f64 / 1000.).min(rest);
                [input, program, rest - input]
            });
            p.row.parse = Some(ms(parsed.duration_since(at)));
            p.parsed = Some(parsed);
        }
    }

    pub fn drawn(&mut self, route: u64, id: &str) {
        if !self.running || route != self.route {
            return;
        }
        let Some(stream) = self.streams.get_mut(id) else {
            return;
        };
        let now = Instant::now();
        while let Some(mut p) = stream
            .pending
            .pop_front_if(|p| p.parsed.is_some() || now.duration_since(p.sent) >= TIMEOUT)
        {
            if let Some(parsed) = p.parsed {
                p.row.render = Some(ms(now.duration_since(parsed)));
                p.row.total = Some(ms(now.duration_since(p.sent)));
            }
            self.rows.push_back(p.row);
            self.dirty = true;
        }
        self.rows.drain(..self.rows.len().saturating_sub(LIMIT));
    }

    /// The window's existing timer also completes keys that got no output.
    pub fn tick(&mut self) -> bool {
        if !self.running {
            return false;
        }
        let now = Instant::now();
        for stream in self.streams.values_mut() {
            while let Some(p) = stream
                .pending
                .pop_front_if(|p| now.duration_since(p.sent) >= TIMEOUT)
            {
                self.rows.push_back(p.row);
                self.dirty = true;
            }
        }
        self.rows.drain(..self.rows.len().saturating_sub(LIMIT));
        std::mem::take(&mut self.dirty)
    }

    pub fn indicator(&self) -> Option<String> {
        self.running
            .then(|| tn("latency.indicator", self.rows.len(), &[]))
    }

    pub fn copy(&self, cx: &mut Context<Workspace>) {
        if !self.has_report() {
            return;
        }
        let Some(start) = self.start else { return };
        let build = if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        };
        let mut text = format!(
            "{} {:.2} s\nGPUI {}\n{}: app {build}\n",
            local("Skiff keystroke latency,", "Latencia de teclado de Skiff,", "Skiff 按键延迟"),
            start.elapsed().unwrap_or_default().as_secs_f64(),
            std::env::consts::OS,
            local("Build", "Compilación", "构建")
        );
        for (busy, title) in [
            (false, local("Quiet session", "Sesión sin salida", "无输出的会话")),
            (true, local("Session printing", "Sesión con salida", "有输出的会话")),
        ] {
            let rows: Vec<_> = self.rows.iter().filter(|r| r.busy == busy).collect();
            let _ = writeln!(
                text,
                "\n{title}: {} {}\n  {:10} {:>7} {:>7} {:>7} {:>7} {:>7}",
                rows.len(),
                if rows.len() == 1 { local("key", "tecla", "次按键") } else { local("keys", "teclas", "次按键") },
                local("stage", "etapa", "阶段"),
                "n",
                "p50",
                "p90",
                "p99",
                "max"
            );
            let mut stage = |name: &str, value: fn(&Row) -> Option<f64>| {
                let mut xs: Vec<_> = rows.iter().filter_map(|r| value(r)).collect();
                xs.sort_unstable_by(f64::total_cmp);
                let _ = write!(text, "  {name:10} {:7}", xs.len());
                if let Some(max) = xs.last() {
                    for p in [50, 90, 99] {
                        let _ = write!(text, " {:7.2}", percentile(&xs, p));
                    }
                    let _ = write!(text, " {max:7.2}");
                }
                text.push('\n');
            };
            if rows.iter().any(|r| r.split.is_some()) {
                stage("daemon-in", |r| Some(r.split?[0]));
                stage("program", |r| Some(r.split?[1]));
                stage("daemon-out", |r| Some(r.split?[2]));
            }
            stage("echo", |r| r.echo);
            stage("parse", |r| r.parse);
            stage("render", |r| r.render);
            stage("total", |r| r.total);
            let missing = rows.iter().filter(|r| r.echo.is_none()).count();
            if missing > 0 {
                let _ = writeln!(text, "  {}: {missing}", local("no echo within 1 s", "sin eco en 1 s", "1 秒内无回显"));
            }
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
}

impl Workspace {
    pub fn trace_indicator(&self, label: String, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let button = Button::new("trace-indicator")
            .focusable(false)
            .flex()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .text_color(rgb(t.waiting_text))
            .hover(move |s| s.text_color(rgb(t.text)))
            .child(div().size(px(7.)).rounded(px(4.)).bg(rgb(t.waiting_text)))
            .child(label)
            .on_click(cx.listener(|this, _, _, cx| {
                if this.latency.running() {
                    this.latency.toggle();
                    cx.notify();
                }
            }));
        self.tip(button, tr("latency.stop")).into_any_element()
    }

    pub fn trace_hud(&self, id: &str) -> Option<AnyElement> {
        if !self.latency.running() {
            return None;
        }
        let t = self.tokens;
        // diagnostics/latency.ts refreshes percentiles at most four times a second.
        let mut cache = self.latency.hud.borrow_mut();
        let route = self.hosts.generation;
        if cache.as_ref().is_none_or(|hud| {
            hud.route != route || hud.id != id || hud.at.elapsed() >= Duration::from_millis(250)
        }) {
            let mut totals: Vec<_> = self
                .latency
                .rows
                .iter()
                .filter(|r| r.id == id && r.route == self.hosts.generation)
                .filter_map(|r| r.total)
                .collect();
            let last = totals.last().copied();
            let label = last.map_or_else(
                || tr("latency.typeToMeasure").to_owned(),
                |ms| format!("{ms:.1} ms"),
            );
            let detail = if totals.is_empty() {
                tr("latency.on").to_owned()
            } else {
                totals.sort_unstable_by(f64::total_cmp);
                tn(
                    "latency.percentiles",
                    totals.len(),
                    &[
                        ("p50", &format!("{:.1}", percentile(&totals, 50))),
                        ("p99", &format!("{:.1}", percentile(&totals, 99))),
                    ],
                )
            };
            *cache = Some(Hud {
                route,
                id: id.to_owned(),
                at: Instant::now(),
                last,
                label,
                detail,
            });
        }
        let hud = cache.as_ref()?;
        Some(
            div()
                .absolute()
                .right(px(8.))
                .bottom(px(8.))
                .flex()
                .flex_col()
                .items_end()
                .gap(px(2.))
                .px(px(8.))
                .py(px(6.))
                .bg(rgba_of(t.bg_deep, 0.85))
                .border_1()
                .border_color(rgb(t.rule_strong))
                .text_color(rgb(t.text_2))
                .font_family("JetBrains Mono")
                .text_size(px(11.))
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(if hud.last.is_some_and(|v| v > 33.) {
                            t.waiting_text
                        } else {
                            t.text
                        }))
                        .child(hud.label.clone()),
                )
                .child(hud.detail.clone())
                .into_any_element(),
        )
    }
}
