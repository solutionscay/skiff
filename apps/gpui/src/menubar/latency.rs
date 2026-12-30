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
    input::InputStart,
    tree::rgba_of,
};
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    Styled, base::Button, div, px, rgb,
};
use skiff_core::protocol::EchoTimes;

const LIMIT: usize = 20_000;
const SWITCH_LIMIT: usize = 256;
const PROBE: Duration = Duration::from_millis(50);
const SLOW: Duration = Duration::from_millis(50);
const DELAY_LIMIT: usize = 512;
const BUSY: Duration = Duration::from_millis(250);
const TIMEOUT: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct Latency {
    start: Option<Instant>,
    running: bool,
    dispatch: Rc<Cell<Option<Instant>>>,
    key_hooks: Option<[gpui::Subscription; 2]>,
    probe: Option<gpui::Task<()>>,
    delays: VecDeque<(Duration, Duration)>,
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
    sent_ms: f64,
    busy: bool,
    echo: Option<f64>,
    split: Option<[f64; 3]>,
    parse: Option<f64>,
    render: Option<f64>,
    input: Option<Duration>,
    text: Option<Duration>,
    wait: Option<f64>,
    paint: Option<f64>,
    total: Option<Duration>,
}

impl Row {
    fn write_send(&self, text: &mut String, state: &str) {
        let _ = write!(text, "{:.3}\t{state}", self.sent_ms);
        write_value(text, self.input.map(ms));
        write_value(text, self.text.map(ms));
    }

    fn measured(&self) -> Option<Duration> {
        Some(self.total? + self.input.or(self.text)?)
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.
}

fn write_value(text: &mut String, value: Option<f64>) {
    if let Some(value) = value {
        let _ = write!(text, "\t{value:.3}");
    } else {
        text.push_str("\t-");
    }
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
        !self.rows.is_empty() || !self.switches.is_empty() || !self.delays.is_empty()
    }

    pub fn toggle_trace(&mut self, window: &mut gpui::Window, cx: &mut Context<Workspace>) {
        self.toggle();
        if !self.running {
            return;
        }

        // GPUI intercepts before key bindings. Only direct key handlers consume
        // the stamp. Pending chords can replay other events without interception.
        let owner = window.window_handle().window_id();
        let dispatch = self.dispatch.clone();
        let intercept = cx.intercept_keystrokes(move |event, window, _| {
            if window.window_handle().window_id() == owner {
                let direct = window.pending_input().is_none() && !event.keystroke.is_modifier_key();
                dispatch.set(direct.then(Instant::now));
            }
        });
        // GPUI signals pending input changes after dispatch, including consumed
        // actions and deferred chords. Discard any stamp left unclaimed.
        let clear = cx.observe_pending_input(window, |view, _, _| {
            view.latency.dispatch.set(None);
        });
        self.key_hooks = Some([intercept, clear]);

        // Resume on the foreground executor. A late wake records one observation,
        // then sets a fresh deadline. Never request a frame for the timer.
        self.probe = Some(cx.spawn(async move |view, cx| {
            loop {
                let due = Instant::now() + PROBE;
                cx.background_executor().timer(PROBE).await;
                let now = Instant::now();
                if now.duration_since(due) > SLOW
                    && view
                        .update(cx, |view, _| view.latency.record_delay(due, now))
                        .is_err()
                {
                    break;
                }
            }
        }));
    }

    pub fn take_dispatch(&self) -> Option<Instant> {
        self.dispatch.take()
    }

    fn record_delay(&mut self, due: Instant, now: Instant) {
        let Some(start) = self.start else { return };
        let late = now.duration_since(due);
        if !self.running || due < start || late <= SLOW {
            return;
        }
        if self.delays.len() == DELAY_LIMIT {
            self.delays.pop_front();
        }
        self.delays.push_back((now.duration_since(start), late));
    }

    fn toggle(&mut self) {
        if self.running {
            self.tick();
            self.running = false;
            self.key_hooks = None;
            self.dispatch.set(None);
            self.probe = None;
            self.cancel_sidebar_frame();
            self.streams.clear();
            self.stream_count = 0;
            self.pending_count = 0;
        } else {
            *self = Self {
                start: Some(Instant::now()),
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

    pub fn sent(&mut self, route: u64, id: &str, at: Instant, boundary: Option<InputStart>) {
        let Some(start) = self.start else { return };
        if !self.running || self.pending_count >= LIMIT {
            return;
        }
        let Some(stream) = self.stream(route, id) else {
            return;
        };
        let busy = stream.last.is_some_and(|t| at.duration_since(t) < BUSY);
        let (input, text) = match boundary {
            Some(InputStart::Key(t)) => (at.checked_duration_since(t), None),
            Some(InputStart::Text(t)) => (None, at.checked_duration_since(t)),
            None => (None, None),
        };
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
                sent_ms: ms(at.duration_since(start)),
                input,
                text,
                busy,
                ..Row::default()
            },
            parsed: None,
        });
        self.pending_count += 1;
    }

    pub fn output(&mut self, route: u64, id: &str, at: Instant, times: Option<EchoTimes>) {
        self.output_at(route, id, at, times, Instant::now());
    }

    fn output_at(
        &mut self,
        route: u64,
        id: &str,
        at: Instant,
        times: Option<EchoTimes>,
        parsed: Instant,
    ) {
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

    pub fn drawn(&mut self, route: u64, id: &str, paint: Instant, now: Instant) {
        if !self.running {
            return;
        }
        let Some(stream) = self.streams.get_mut(&route).and_then(|s| s.get_mut(id)) else {
            return;
        };
        while let Some(mut p) = stream
            .pending
            .pop_front_if(|p| p.parsed.is_some() || now.duration_since(p.sent) >= TIMEOUT)
        {
            self.pending_count -= 1;
            if let Some(parsed) = p.parsed {
                p.row.render = Some(ms(now.duration_since(parsed)));
                p.row.wait = paint.checked_duration_since(parsed).map(ms);
                p.row.paint = Some(ms(now.duration_since(paint)));
                p.row.total = Some(now.duration_since(p.sent));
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
            if self.switches.is_empty() && self.delays.is_empty() {
                local("Skiff keystroke latency,", "Latencia de teclado de Skiff,", "Skiff 按键延迟")
            } else {
                local("Skiff latency,", "Latencia de Skiff,", "Skiff 延迟")
            },
            start.elapsed().as_secs_f64(),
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
            stage("total", |r| r.total.map(ms));
            if !rows.is_empty() {
                stage(local("input", "entrada", "输入"), |r| r.input.map(ms));
                stage(local("text", "texto", "文本"), |r| r.text.map(ms));
                stage(local("wait", "espera", "等待"), |r| r.wait);
                stage(local("paint", "pintura", "绘制"), |r| r.paint);
                stage(local("measured", "medido", "实测"), |r| r.measured().map(ms));
            }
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
        self.write_samples(&mut text);
        self.write_delays(&mut text);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    fn write_delays(&self, text: &mut String) {
        if self.delays.is_empty() {
            return;
        }
        let _ = writeln!(
            text,
            "\n{}",
            local(
                "UI timer > 50 ms late. Lateness excludes the 50 ms interval. Scheduling delay alone cannot identify the cause.\nwake from trace start (ms)\tlate (ms)",
                "Temporizador de la interfaz con más de 50 ms de retraso. Se descuenta el intervalo de 50 ms. El retraso no identifica la causa.\nactivación desde el inicio (ms)\tretraso (ms)",
                "界面计时器延迟超过 50 ms。延迟已扣除 50 ms 的预期间隔。仅凭调度延迟无法确定原因。\n跟踪开始后唤醒时间 (ms)\t延迟 (ms)",
            )
        );
        for &(wake, late) in &self.delays {
            let _ = writeln!(text, "{:.3}\t{:.6}", ms(wake), ms(late));
        }
    }

    fn write_samples(&self, text: &mut String) {
        if self.rows.is_empty() {
            return;
        }
        let _ = writeln!(
            text,
            "\n{}",
            local(
                "Input starts at GPUI key interception. Text starts at the text commit callback, including IME. Both end just before input submission. OS queue time is unknown.\nEcho ends at the next output, which may be unrelated. Render = wait after parsing + terminal paint. Total runs from send to paint end. Measured = total + input or text. Screen presentation is unmeasured.",
                "Entrada desde la interceptación de la tecla en GPUI. Texto desde la confirmación de texto, incluido el IME. Ambos terminan justo antes de enviar la entrada. Se desconoce la espera en la cola del sistema.\nEl eco termina en la siguiente salida, que puede ser ajena a la tecla. Renderizado = espera tras el análisis + pintura del terminal. Total desde el envío hasta el fin de la pintura. Medido = total + entrada o texto. No se mide la presentación en pantalla.",
                "输入从 GPUI 拦截按键时开始，文本从文本提交回调（含输入法）开始，两者均在发送输入前结束。系统队列等待时间未知。\n回显截至下一次输出，该输出可能与按键无关。渲染 = 解析后等待 + 终端绘制。总耗时从发送到绘制结束。实测 = 总耗时 + 输入或文本耗时。未测量屏幕呈现时间。",
            )
        );
        let state = |row: &Row| {
            if row.busy {
                local("printing", "con salida", "有输出")
            } else {
                local("quiet", "sin salida", "静默")
            }
        };
        let mut slow = self
            .rows
            .iter()
            .filter_map(|row| {
                let total = row.total?;
                (row.measured().unwrap_or(total) > SLOW).then_some((row, ms(total)))
            })
            .peekable();
        if slow.peek().is_some() {
            let _ = writeln!(
                text,
                "{}",
                local(
                    "Measured or total > 50 ms. All times in ms. Send is relative to trace start. - = missing.",
                    "Medido o total > 50 ms. Tiempos en ms. Envío desde el inicio de la traza. - = sin datos.",
                    "实测或总耗时 > 50 ms（发送时间从跟踪开始算起，单位为 ms，- 表示缺失）",
                )
            );
            let _ = writeln!(
                text,
                "{}",
                local(
                    "send\tstate\tinput\ttext\tdaemon-in\tprogram\tdaemon-out\techo\tparse\twait\tpaint\trender\ttotal\tmeasured",
                    "envío\testado\tentrada\ttexto\tentrada al daemon\tprograma\tsalida del daemon\teco\tanálisis\tespera\tpintura\trenderizado\ttotal\tmedido",
                    "发送\t状态\t输入\t文本\t守护进程输入\t程序\t守护进程输出\t回显\t解析\t等待\t绘制\t渲染\t总耗时\t实测",
                )
            );
            for (row, total) in slow {
                row.write_send(text, state(row));
                let [input, program, output] = row.split.map(|s| s.map(Some)).unwrap_or([None; 3]);
                for value in [
                    input, program, output, row.echo, row.parse, row.wait, row.paint, row.render,
                ] {
                    write_value(text, value);
                }
                // Preserve nanoseconds so a total above the cutoff never reads as 50 ms.
                let _ = write!(text, "\t{total:.6}");
                if let Some(measured) = row.measured() {
                    let _ = writeln!(text, "\t{:.6}", ms(measured));
                } else {
                    text.push_str("\t-\n");
                }
            }
        }
        let mut timeouts = self.rows.iter().filter(|r| r.echo.is_none()).peekable();
        if timeouts.peek().is_some() {
            let _ = writeln!(
                text,
                "{}",
                local(
                    "No output within 1 s (ms, - = missing)\nsend from trace start\tstate\tinput\ttext",
                    "Sin salida en 1 s (ms, - = sin datos)\nenvío desde el inicio\testado\tentrada\ttexto",
                    "1 秒内无输出（ms，- 表示缺失）\n跟踪开始后发送时间\t状态\t输入\t文本",
                )
            );
            for row in timeouts {
                row.write_send(text, state(row));
                text.push('\n');
            }
        }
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
                .filter_map(|r| r.total.map(ms))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_input_and_late_wakes() {
        let mut trace = Latency::default();
        trace.toggle();
        let start = trace.start.unwrap();
        let at = |n| start + Duration::from_millis(n);
        let id = "/secret/session";

        // Two outputs reach the same paint. Only the first key exceeds 50 ms.
        trace.dispatch.set(Some(at(1)));
        let key = trace.take_dispatch().map(InputStart::Key);
        assert_eq!(trace.take_dispatch(), None);
        trace.sent(1, id, at(11), key);
        trace.output_at(1, id, at(15), None, at(17));
        trace.sent(1, id, at(22), Some(InputStart::Text(at(19))));
        trace.sent(1, id, at(23), None);
        trace.output_at(1, id, at(25), None, at(29));
        trace.drawn(1, id, at(45), at(56));

        let rows = &trace.rows;
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].input, None);
        assert_eq!(rows[1].measured(), Some(Duration::from_millis(37)));
        assert_eq!(rows[1].wait, Some(16.));
        assert_eq!(rows[1].paint, Some(11.));
        assert_eq!(rows[1].render, Some(27.));
        assert_eq!(rows[2].measured(), None);
        let mut text = String::new();
        trace.write_samples(&mut text);
        assert!(text.ends_with("11.000\tquiet\t10.000\t-\t-\t-\t-\t4.000\t2.000\t28.000\t11.000\t39.000\t45.000000\t55.000000\n"));
        assert!(!text.contains(id));

        trace.toggle();
        trace.toggle();
        let due = trace.start.unwrap() + PROBE;
        trace.record_delay(due, due + SLOW);
        assert!(!trace.has_report());
        trace.record_delay(due, due + Duration::from_millis(51));
        assert!(trace.has_report());
        assert!(!trace.tick());
        text.clear();
        trace.write_delays(&mut text);
        assert!(text.ends_with("101.000\t51.000000\n"));
        for n in 1..=DELAY_LIMIT {
            trace.record_delay(due, due + Duration::from_millis(51 + n as u64));
        }
        assert_eq!(trace.delays.len(), DELAY_LIMIT);
        assert_eq!(trace.delays[0].1, Duration::from_millis(52));
        trace.toggle();
        trace.record_delay(due, due + TIMEOUT);
        assert_eq!(trace.delays[0].1, Duration::from_millis(52));
        trace.toggle();
        assert!(!trace.has_report());
    }

    #[test]
    fn slow_samples() {
        let mut trace = Latency::default();
        trace.toggle();
        let start = trace.start.unwrap();
        let id = "/private/session-secret";
        let route = 987654321;
        let mut sample = |offset, echo, total: Option<f64>| {
            trace.sent(route, id, start + Duration::from_millis(offset), None);
            let stream = trace.streams.get_mut(&route).unwrap().get_mut(id).unwrap();
            let mut row = stream.pending.pop_front().unwrap().row;
            row.echo = echo;
            row.total = total.map(|t: f64| Duration::from_secs_f64(t / 1000.));
            row
        };
        let mut printing = sample(4, Some(63.), Some(79.));
        printing.busy = true;
        printing.split = Some([1., 60., 2.]);
        printing.parse = Some(7.);
        printing.render = Some(9.);
        let rows = [
            sample(1, Some(42.), Some(49.999)),
            sample(2, Some(42.), Some(50.)),
            sample(3, Some(42.), Some(50.0001)),
            printing,
            sample(5, Some(42.), None), // Output without a draw.
            sample(6, None, None),
        ];
        trace.rows.extend(rows);

        let mut text = String::new();
        trace.write_samples(&mut text);
        let rows: Vec<_> = text
            .lines()
            .filter(|line| line.starts_with(|c: char| c.is_ascii_digit()))
            .collect();
        assert_eq!(
            rows,
            [
                "3.000\tquiet\t-\t-\t-\t-\t-\t42.000\t-\t-\t-\t-\t50.000100\t-",
                "4.000\tprinting\t-\t-\t1.000\t60.000\t2.000\t63.000\t7.000\t-\t-\t9.000\t79.000000\t-",
                "6.000\tquiet\t-\t-",
            ]
        );
        assert!(text.contains("No output within 1 s"));
        assert!(!text.contains("session-secret"));
        assert!(!text.contains(&route.to_string()));
    }
}
