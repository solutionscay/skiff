//! diagnostics/latency.ts for the native terminal. Keep timings in this
//! window only. Never retain key values or terminal contents.
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    fmt::Write,
    rc::Rc,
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
const SWITCH_LIMIT: usize = 256;
const BUSY: Duration = Duration::from_millis(250);
const TIMEOUT: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct Latency {
    start: Option<SystemTime>,
    running: bool,
    // Session IDs are local to a Host connection. A reconnect gets a new generation.
    streams: HashMap<u64, HashMap<String, Stream>>,
    stream_count: usize,
    pending_count: usize,
    rows: VecDeque<Row>,
    switches: VecDeque<Switch>,
    awaiting_frame: bool,
    dirty: bool,
    hud: RefCell<Option<Hud>>,
}

struct Switch {
    skippers: bool,
    click: Instant,
    save: f64,
    render: Option<f64>,
    rows: Option<f64>,
    paint: Rc<Cell<Option<f64>>>,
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

fn write_stage(text: &mut String, name: &str, xs: &mut [f64]) {
    xs.sort_unstable_by(f64::total_cmp);
    let _ = write!(text, "  {name:10} {:7}", xs.len());
    if let Some(max) = xs.last() {
        for p in [50, 90, 99] {
            let _ = write!(text, " {:7.2}", percentile(&xs, p));
        }
        let _ = write!(text, " {max:7.2}");
    }
    text.push('\n');
}

impl Latency {
    pub fn running(&self) -> bool {
        self.running
    }
    pub fn has_report(&self) -> bool {
        !self.rows.is_empty() || !self.switches.is_empty()
    }

    pub fn toggle(&mut self) {
        if self.running {
            self.tick();
            self.running = false;
            self.cancel_sidebar_frame();
            self.streams.clear();
            self.stream_count = 0;
            self.pending_count = 0;
        } else {
            *self = Self {
                start: Some(SystemTime::now()),
                running: true,
                ..Self::default()
            };
        }
    }

    pub fn sidebar_saved(&mut self, skippers: bool, click: Instant) {
        let save = ms(click.elapsed());
        if self.switches.len() == SWITCH_LIMIT {
            self.switches.pop_front();
        }
        self.switches.push_back(Switch {
            skippers,
            click,
            save,
            render: None,
            rows: None,
            paint: Rc::default(),
        });
        self.awaiting_frame = true;
    }

    pub fn cancel_sidebar_frame(&mut self) {
        self.awaiting_frame = false;
    }

    pub fn sidebar_render(&mut self, skippers: bool) {
        if self.awaiting_frame {
            let sample = self.switches.back_mut().unwrap();
            self.awaiting_frame = sample.skippers == skippers;
            if self.awaiting_frame {
                sample.render = Some(ms(sample.click.elapsed()));
            }
        }
    }

    pub fn measuring_sidebar(&self) -> bool {
        self.awaiting_frame
    }

    pub fn sidebar_rows(&mut self, build: Duration) {
        self.switches.back_mut().unwrap().rows = Some(ms(build));
    }

    // Only the first frame can supply this sample. A hidden sidebar leaves
    // paint missing. The last child runs during GPUI paint, before presentation.
    pub fn sidebar_paint_marker(&mut self) -> Option<AnyElement> {
        if !std::mem::take(&mut self.awaiting_frame) {
            return None;
        }
        let sample = self.switches.back()?;
        sample.rows?;
        let click = sample.click;
        let paint = sample.paint.clone();
        Some(
            gpui::canvas(
                |_, _, _| (),
                move |_, _, _, _| paint.set(Some(ms(click.elapsed()))),
            )
            .absolute()
            .size_0()
            .into_any_element(),
        )
    }

    fn stream(&mut self, route: u64, id: &str) -> Option<&mut Stream> {
        // Bound output-only history as well as pending keys. At capacity,
        // keep matching existing streams until the timer retires idle ones.
        if self.stream_count >= LIMIT {
            return self.streams.get_mut(&route)?.get_mut(id);
        }
        let sessions = self.streams.entry(route).or_default();
        if !sessions.contains_key(id) {
            sessions.insert(id.to_owned(), Stream::default());
            self.stream_count += 1;
        }
        sessions.get_mut(id)
    }

    pub fn sent(&mut self, route: u64, id: &str, at: Instant) {
        if self.pending_count >= LIMIT {
            return;
        }
        let Some(stream) = self.stream(route, id) else {
            return;
        };
        let busy = stream.last.is_some_and(|t| at.duration_since(t) < BUSY);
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
        self.pending_count += 1;
    }

    pub fn output(&mut self, route: u64, id: &str, at: Instant, times: Option<EchoTimes>) {
        let parsed = Instant::now();
        let Some(stream) = self.stream(route, id) else {
            return;
        };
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
        if !self.running {
            return;
        }
        let Some(stream) = self.streams.get_mut(&route).and_then(|s| s.get_mut(id)) else {
            return;
        };
        let now = Instant::now();
        while let Some(mut p) = stream
            .pending
            .pop_front_if(|p| p.parsed.is_some() || now.duration_since(p.sent) >= TIMEOUT)
        {
            self.pending_count -= 1;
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
        self.streams.retain(|_, sessions| {
            sessions.retain(|_, stream| {
                while let Some(p) = stream
                    .pending
                    .pop_front_if(|p| now.duration_since(p.sent) >= TIMEOUT)
                {
                    self.pending_count -= 1;
                    self.rows.push_back(p.row);
                    self.dirty = true;
                }
                if !stream.pending.is_empty() {
                    return true;
                }
                if stream.last.is_some_and(|t| now.duration_since(t) < BUSY) {
                    return true;
                }
                self.stream_count -= 1;
                false
            });
            !sessions.is_empty()
        });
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
            if self.switches.is_empty() {
                local("Skiff keystroke latency,", "Latencia de teclado de Skiff,", "Skiff 按键延迟")
            } else {
                local("Skiff latency,", "Latencia de Skiff,", "Skiff 延迟")
            },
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
                write_stage(&mut text, name, &mut xs);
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
        if !self.switches.is_empty() {
            let _ = writeln!(
                text,
                "\n{}",
                local(
                    "Sidebar clicks (ms). save = preference call return, render = render start, paint = GPUI paint marker. All from click dispatch. rows = row build duration. Display presentation unmeasured.",
                    "Clics del panel lateral (ms). save = retorno del guardado, render = inicio del renderizado, paint = marca de pintado de GPUI. Desde el clic. rows = duración de la construcción de filas. Sin medición de presentación en pantalla.",
                    "侧栏点击（毫秒）。从点击分发到保存调用返回 (save)、开始渲染 (render)、GPUI 绘制标记 (paint)。rows 为构建行的耗时。未测量屏幕呈现时间。",
                )
            );
            for (skippers, title) in [
                (false, "Skippers → Tree"),
                (true, "Tree → Skippers"),
            ] {
                let samples: Vec<_> = self
                    .switches
                    .iter()
                    .filter(|s| s.skippers == skippers)
                    .collect();
                if samples.is_empty() {
                    continue;
                }
                let _ = writeln!(
                    text,
                    "{title} ({})\n  {:10} {:>7} {:>7} {:>7} {:>7} {:>7}",
                    samples.len(),
                    local("stage", "etapa", "阶段"), "n", "p50", "p90", "p99", "max"
                );
                let mut stage = |name: &str, value: fn(&Switch) -> Option<f64>| {
                    let mut xs: Vec<_> = samples.iter().filter_map(|s| value(s)).collect();
                    write_stage(&mut text, name, &mut xs);
                };
                stage("save", |s| Some(s.save));
                stage("render", |s| s.render);
                stage("rows", |s| s.rows);
                stage("paint", |s| s.paint.get());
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
