//! The strip has its own time extent. A drag freezes its scale until release.
use crate::i18n;
use super::{DAY, HOUR, MIN_LEN, Recorder, SEC, Win, axis_label, clamp_len, local, pad};
use crate::{
    Workspace, icons,
    mission::{clock_time, now_ms},
    store,
    theme::mix,
    tree::rgba_of,
};
use gpui::{
    AnyElement, Bounds, Context, CursorStyle, DispatchPhase, FontWeight, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollEvent, SharedString, Window,
    base::Button,
    canvas, div, phi, prelude::*, px, rgb, svg,
};

const SPANS: [f64; 4] = [6. * HOUR, DAY, 7. * DAY, f64::INFINITY];
const SPAN_KEY: &str = "skiff.recorder.span";
const QUIET_KEY: &str = "skiff.recorder.quiet";
const ROOM: f32 = 14.;

pub(in crate::mission) fn duration(ms: f64) -> String {
    let s = (ms / SEC).round() as u64;
    let m = s / 60;
    match m {
        0 => i18n::tn("recorder.dur.s", s as usize, &[]),
        1..60 => i18n::tn("recorder.dur.m", m as usize, &[]),
        60..=2880 if m % 60 == 0 => i18n::tn("recorder.dur.h", (m / 60) as usize, &[]),
        60..=2880 => i18n::fill(i18n::tr("recorder.dur.hm"), &[("h", &(m / 60).to_string()), ("m", &(m % 60).to_string())]),
        _ if m / 60 % 24 == 0 => i18n::tn("recorder.dur.d", (m / 1440) as usize, &[]),
        _ => i18n::fill(i18n::tr("recorder.dur.dh"), &[("d", &(m / 1440).to_string()), ("h", &(m / 60 % 24).to_string())]),
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Strip {
    pub s: f64,
    pub e: f64,
    tail: bool,
    span: usize,
}
impl Strip {
    fn width(self) -> f64 {
        (self.e - self.s).max(1.)
    }
    fn around(self, w: Win, now: f64, reach: f64, reset: bool) -> Self {
        let (start, b) = w.range(now);
        let a = start.max(b - SPANS[self.span]);
        let hi = now + pad(w.len);
        let lo = reach.min(a);
        let len = SPANS[self.span].min(hi - lo);
        let mut s = if self.tail {
            hi - len
        } else if reset {
            (a + b - len) / 2.
        } else {
            (self.s + self.e - len) / 2.
        };
        if a < s {
            s = a
        } else if b > s + len {
            s = b - len
        }
        s = s.min(hi - len).max(lo);
        Self {
            s,
            e: s + len,
            tail: s + len >= hi - 1.,
            ..self
        }
    }
    fn place(self, a: f64, b: f64, now: f64, keep: Option<f64>) -> Win {
        let len = ((b - a) / 1.06).min(b - a - 30. * SEC).max(MIN_LEN);
        if a + len >= now || self.tail && b >= self.e - 1. {
            Win {
                len: keep.unwrap_or((now - a).max(MIN_LEN)),
                at: now,
                follow: true,
            }
        } else {
            Win {
                len,
                at: a + len,
                follow: false,
            }
        }
    }
    fn keep(self, w: Win, now: f64) -> Win {
        let (start, b) = w.range(now);
        let a = start.max(b - self.width());
        let d = (self.e - b).min(0.).max(self.s - a);
        if a == start && d == 0. {
            return w;
        }
        self.place(a + d, b + d, now, (start == a).then_some(w.len))
    }
    fn drag(self, w: Win, part: Part, delta: f64, now: f64) -> Win {
        let (mut a, mut b) = w.range(now);
        let least = MIN_LEN + pad(MIN_LEN);
        match part {
            Part::Left => a = (a + delta).min(b - least).max(self.s),
            Part::Right => b = (b + delta).max(a + least).min(self.e),
            Part::Box => {
                let d = delta.min(self.e - b).max(self.s - a);
                a += d;
                b += d;
            }
            Part::Lane => unreachable!(),
        }
        if (a, b) == w.range(now) {
            return w;
        }
        self.place(a, b, now, (part == Part::Box).then_some(w.len))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Left,
    Right,
    Box,
    Lane,
}
#[derive(Clone, Copy)]
pub(super) struct Drag {
    part: Part,
    origin: Point<Pixels>,
    last: Pixels,
    now: f64,
    per_px: f64,
    w: Win,
    strip: Strip,
    center: Option<f64>,
    moved: bool,
}
#[derive(Clone, Copy)]
enum Action {
    Earlier,
    Later,
    Span(usize),
    Quiet,
}

impl Recorder {
    pub(super) fn reset_nav(&mut self) {
        let span = store::get(SPAN_KEY)
            .and_then(|v| {
                if v == "all" {
                    Some(3)
                } else {
                    let ms = v.parse::<f64>().ok()?;
                    SPANS.iter().position(|s| *s == ms)
                }
            })
            .unwrap_or_else(|| {
                SPANS
                    .iter()
                    .position(|s| self.win.len + pad(self.win.len) < s / 2.)
                    .unwrap_or(3)
            });
        self.strip = Strip {
            span,
            tail: true,
            ..Default::default()
        };
        self.show_quiet = store::get(QUIET_KEY).as_deref() == Some("show");
        self.drag = None;
        self.sweep = 0.;
    }
    fn span(&mut self, i: usize) {
        self.strip.span = i;
        let text = if i == 3 {
            "all".into()
        } else {
            SPANS[i].to_string()
        };
        store::set(SPAN_KEY, Some(&text));
    }
    pub(super) fn sync_strip(&mut self, now: f64) {
        if self.drag.is_some_and(|d| d.part != Part::Lane) {
            return;
        }
        let total = self.win.len + pad(self.win.len);
        if let Some(i) = SPANS.iter().position(|s| *s + 1. >= total)
            && i > self.strip.span
        {
            self.span(i);
        }
        self.strip = self.strip.around(self.win, now, self.reach(now), false);
    }
    fn act(&mut self, action: Action) {
        let now = now_ms() as f64;
        let reach = self.reach(now);
        self.sync_strip(now);
        match action {
            Action::Quiet => {
                self.show_quiet = !self.show_quiet;
                store::set(QUIET_KEY, self.show_quiet.then_some("show"));
                self.sweep = 0.;
                return;
            }
            Action::Span(i) => {
                if self.strip.span == i {
                    return;
                }
                self.span(i);
                self.strip = self.strip.around(self.win, now, reach, true);
            }
            Action::Earlier | Action::Later => {
                let len = self.strip.width();
                let end = now + pad(self.win.len);
                let shift = if matches!(action, Action::Earlier) {
                    -0.5
                } else {
                    0.5
                };
                let s = (self.strip.s + len * shift).min(end - len).max(reach);
                self.strip = Strip {
                    s,
                    e: s + len,
                    tail: s + len >= end - 1.,
                    ..self.strip
                };
            }
        }
        self.set_win(self.strip.keep(self.win, now));
    }
    pub(super) fn strip_width(&self, u: f32) -> f32 {
        (f32::from(self.bounds.get().size.width) - 2. * ROOM * u).max(1.)
    }

    fn geometry(&self, now: f64, u: f32) -> (f32, f32, f64) {
        let inner = self.strip_width(u);
        let per = self.strip.width() / f64::from(inner);
        let (a, b) = self.win.range(now);
        let right = ROOM * u + ((b - self.strip.s) / per) as f32;
        (right - (((b - a) / per) as f32).max(12. * u), right, per)
    }
    fn press(&mut self, p: Point<Pixels>, lane: bool, u: f32) {
        self.suppress_click = false;
        let now = now_ms() as f64;
        let (part, per_px, center) = if lane {
            let b = self.time.get();
            if p.x < b.origin.x {
                return;
            }
            (
                Part::Lane,
                (self.win.len + pad(self.win.len)) / f64::from(f32::from(b.size.width)).max(1.),
                None,
            )
        } else {
            let (l, r, per) = self.geometry(now, u);
            let x = f32::from(p.x - self.bounds.get().origin.x);
            let outside = ROOM * u - 2.;
            let part = if (l - outside ..=l + 2.).contains(&x) {
                Part::Left
            } else if (r - 2. ..=r + outside).contains(&x) {
                Part::Right
            } else {
                Part::Box
            };
            let center =
                (x < l - outside || x > r + outside).then_some(self.strip.s + f64::from(x - ROOM * u) * per);
            (part, per, center)
        };
        self.drag = Some(Drag {
            part,
            origin: p,
            last: p.x,
            now,
            per_px,
            w: self.win,
            strip: self.strip,
            center,
            moved: false,
        });
    }
    fn motion(&mut self, p: Point<Pixels>) {
        let Some(d) = &mut self.drag else { return };
        let dx = f32::from(p.x - d.origin.x);
        if !d.moved
            && if d.part == Part::Lane {
                dx.abs() < 4. || dx.abs() < f32::from(p.y - d.origin.y).abs()
            } else {
                dx.abs() < 3.
            }
        {
            return;
        }
        d.moved = true;
        self.suppress_click = true;
        self.win = if d.part == Part::Lane {
            let ms = f64::from(f32::from(d.last - p.x)) * d.per_px;
            d.last = p.x;
            let now = d.now;
            self.win.pan(ms, now, self.reach(now))
        } else {
            d.strip.drag(d.w, d.part, f64::from(dx) * d.per_px, d.now)
        };
    }
    fn release(&mut self) {
        let Some(d) = self.drag.take() else { return };
        if d.moved {
            self.set_win(self.win)
        } else if let Some(t) = d.center {
            let (a, b) = d.w.range(d.now);
            self.set_win(d.strip.drag(d.w, Part::Box, t - (a + b) / 2., d.now));
        }
    }
}

impl Workspace {
    pub(super) fn recorder_wheel(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        let m = e.modifiers;
        let d = e.delta.pixel_delta(px(16.));
        let side = if m.shift && d.y != px(0.) {
            d.y
        } else if m.shift || d.x.abs() > d.y.abs() {
            d.x
        } else {
            px(0.)
        };
        if !crate::keys::primary_gesture(m) && side == px(0.) {
            return;
        }
        cx.stop_propagation();
        let rec = &mut self.mission.rec;
        if rec.drag.is_some() {
            return;
        }
        let now = now_ms() as f64;
        let (reach, w) = (rec.reach(now), rec.win);
        let b = rec.time.get();
        let tw = f64::from(f32::from(b.size.width)).max(1.);
        let (a, end) = w.range(now);
        let next = if crate::keys::primary_gesture(m) {
            let p = f64::from(f32::from(e.position.x - b.origin.x)) / tw;
            let anchor = a + p * (end - a);
            let len = clamp_len(
                w.len * (-f64::from(f32::from(d.y)) * 0.0015).exp(),
                now,
                reach,
            );
            let at = anchor - p.clamp(0., 1.) * (len + pad(len)) + len;
            Win {
                at,
                len,
                follow: false,
            }
            .settle(now, reach, at < a + w.len)
        } else {
            w.pan(-f64::from(f32::from(side)) / tw * (end - a), now, reach)
        };
        rec.set_win(next);
        cx.notify();
    }

    pub(super) fn lane_press(&mut self, e: &MouseDownEvent) {
        self.input_focus = None;
        self.mission.rec.press(e.position, true, self.recorder_scale());
    }

    pub(super) fn navigator(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let rec = &self.mission.rec;
        let t = self.tokens;
        let now = rec.drag.map_or_else(|| now_ms() as f64, |d| d.now);
        let u = self.recorder_scale();
        let width = f32::from(window.viewport_size().width) / u;
        let narrow = width < 600.;
        let (a, _) = rec.win.range(now);
        let stop = if rec.win.follow { now } else { rec.win.at };
        let len = duration(rec.win.len);
        let dates = !(rec.strip.tail && rec.strip.span <= 1);
        let stamp = |ms: f64, full: bool| {
            if full {
                format!("{} {}", axis_label(ms, DAY, false), clock_time(ms as u64))
            } else {
                clock_time(ms as u64)
            }
        };
        let label = |full| i18n::fill(i18n::tr("recorder.window"), &[("start", &(stamp(a, full)).to_string()), ("end", &(stamp(stop, full)).to_string()), ("span", &len.to_string())]);
        let title = label(local(a).1.tm_yday != local(stop).1.tm_yday);
        let text = if width < 920. {
            len.clone()
        } else if dates && width >= 1250. {
            label(true)
        } else if dates && stop - a >= DAY {
            i18n::fill(i18n::tr("recorder.window"), &[("start", &(axis_label(a, DAY, false)).to_string()), ("end", &(axis_label(stop, DAY, false)).to_string()), ("span", &len.to_string())])
        } else {
            label(false)
        };
        let quiet_label = || {
            let key = if rec.show_quiet { "recorder.quietShown" } else { "recorder.quietHidden" };
            i18n::tn(key, rec.board_quiet as usize, &[])
        };
        let button = |action: Action, name: String, enabled: bool, on: bool| {
            let arrow = matches!(action, Action::Earlier | Action::Later);
            let color = if !enabled {
                t.text_dim
            } else if on {
                t.text
            } else {
                t.text_3
            };
            let d = Button::new(SharedString::from(format!("rec-{name}")))
                .focusable(false)
                .accessibility_label(name.clone())
                .disabled(!enabled)
                .line_height(phi())
                .flex_none()
                .h_full()
                .px(px(2. * u))
                .when(enabled, |d| d.cursor_pointer())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.input_focus = None;
                    this.mission.rec.act(action);
                    cx.notify();
                }))
                .child(
                    div()
                        .id("fill")
                        .rounded(px(6. * u))
                        .h(px(28. * u))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(13. * u))
                        .text_color(rgb(color))
                        .when(on && enabled, |d| {
                            d.bg(t.btn_fill()).font_weight(FontWeight::SEMIBOLD)
                        })
                        .when(enabled && !on, |d| {
                            d.hover(|s| s.bg(t.btn_fill()).text_color(rgb(t.text)))
                        })
                        .when(arrow, |d| {
                            d.w(px(28. * u)).child(
                                svg()
                                    .path(icons::path("chevron"))
                                    .size(px(14. * u))
                                    .text_color(rgb(color))
                                    .with_transformation(gpui::Transformation::rotate(
                                        gpui::percentage(if matches!(action, Action::Earlier) {
                                            0.25
                                        } else {
                                            0.75
                                        }),
                                    )),
                            )
                        })
                        .when(!arrow, |d| {
                            d.px(px((if narrow { 4. } else { 10. }) * u)).child(name.clone())
                        }),
                );
            if arrow {
                self.tip(d, name)
            } else if narrow && matches!(action, Action::Quiet) {
                self.tip(
                    d,
                    quiet_label(),
                )
            } else {
                d
            }
        };
        let mut bar = div()
            .flex()
            .flex_none()
            .h(px(40. * u))
            .items_center()
            .bg(rgb(t.frame))
            .border_b_1()
            .border_color(rgb(t.rule))
            .px(px(8. * u))
            .child(button(
                Action::Earlier,
                i18n::tr("recorder.earlier").into(),
                rec.strip.s > rec.reach(now) + 1.,
                false,
            ));
        for (i, name) in [
            i18n::tn("recorder.dur.h", 6, &[]),
            i18n::tn("recorder.dur.d", 1, &[]),
            i18n::tn("recorder.dur.d", 7, &[]),
            i18n::tr("recorder.rangeAll").to_owned(),
        ].iter().enumerate() {
            bar = bar.child(button(
                Action::Span(i),
                name.to_string(),
                true,
                i == rec.strip.span,
            ));
        }
        let (l, r, per) = rec.geometry(now, u);
        let bounds = rec.bounds.clone();
        let view = cx.entity();
        let track = canvas(
            |_, _, _| (),
            move |b: Bounds<Pixels>, _, window, _| {
                if bounds.replace(b) != b {
                    window.refresh();
                }
                let moved = view.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        moved.update(cx, |this, cx| {
                            let rec = &mut this.mission.rec;
                            if rec.drag.is_some() {
                                if e.dragging() {
                                    rec.motion(e.position)
                                } else {
                                    rec.release()
                                }
                                cx.notify();
                            }
                        });
                    }
                });
                let up = view.clone();
                window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && e.button == MouseButton::Left {
                        up.update(cx, |this, cx| {
                            if this.mission.rec.drag.is_some() {
                                this.mission.rec.release();
                                cx.notify();
                            }
                        });
                    }
                });
            },
        )
        .absolute()
        .size_full();
        let strip = div()
            .id("rec-strip")
            .flex_1()
            .min_w_0()
            .mx(px(8. * u))
            .relative()
            .h_full()
            .overflow_hidden()
            .cursor(if rec.drag.is_some_and(|d| d.moved) {
                CursorStyle::ClosedHand
            } else {
                CursorStyle::Crosshair
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    this.input_focus = None;
                    this.mission.rec.press(e.position, false, u);
                    cx.notify();
                }),
            )
            .child(track)
            .children(self.activity_columns(per, u))
            .child(
                div()
                    .absolute()
                    .left(px(ROOM * u + ((now - rec.strip.s) / per) as f32))
                    .h_full()
                    .w(px(1.))
                    .bg(rgb(t.text)),
            )
            .child(
                div()
                    .absolute()
                    .left(px(l))
                    .w(px(r - l))
                    .h_full()
                    .bg(rgba_of(t.text, 0.1))
                    .cursor(if rec.drag.is_some_and(|d| d.moved) {
                        CursorStyle::ClosedHand
                    } else {
                        CursorStyle::OpenHand
                    }),
            )
            .children([l, r].into_iter().enumerate().map(|(i, x)| {
                div()
                    .absolute()
                    .left(px(x - if i == 0 { ROOM * u - 2. } else { 2. }))
                    .h_full()
                    .w(px(ROOM * u))
                    .cursor(CursorStyle::ResizeLeftRight)
                    .child(
                        div()
                            .absolute()
                            .left(px(if i == 0 { ROOM * u - 2. } else { 0. }))
                            .h_full()
                            .w(px(2.))
                            .bg(rgb(t.text_3)),
                    )
            }));
        let quiet = i18n::tn("recorder.quietHost", rec.board_quiet as usize, &[]);
        let quiet_text = quiet_label();
        bar.child(button(
            Action::Later,
            i18n::tr("recorder.later").into(),
            !rec.strip.tail,
            false,
        ))
        .child(strip)
        .child(
            self.tip(
                div()
                    .id("rec-window")
                    .flex_none()
                    .w(px(if width < 920. {
                        if narrow { 72. } else { 90. }
                    } else if dates && width >= 1250. {
                        372.
                    } else {
                        254.
                    } * u))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .px(px((if narrow { 4. } else { 14. }) * u))
                    .font_family("JetBrains Mono")
                    .text_size(px(13. * u))
                    .text_color(rgb(t.text_2))
                    .child(text),
                if rec.win.follow {
                    i18n::arg("recorder.following", "window", &title)
                } else {
                    title
                },
            ),
        )
        .child(button(
            Action::Quiet,
            if narrow { quiet } else { quiet_text },
            rec.board_quiet > 0,
            rec.show_quiet,
        ))
        .into_any_element()
    }

    fn activity_columns(&self, per: f64, u: f32) -> Vec<gpui::Div> {
        let t = self.tokens;
        let rec = &self.mission.rec;
        let mut out = vec![];
        let colors = [mix(t.frame, t.text_3, 0.6), t.waiting, t.error];
        let max = rec
            .columns
            .iter()
            .map(|(_, v)| v.iter().sum::<usize>())
            .max()
            .unwrap_or(1)
            .max(4) as f32;
        let x = |at: f64| ROOM * u + ((at - rec.strip.s) / per) as f32;
        let mut day =
            ((rec.strip.s + local(rec.strip.s).0) / DAY).ceil() * DAY - local(rec.strip.s).0;
        while rec.strip.width() > DAY && day < rec.strip.e {
            out.push(
                div()
                    .absolute()
                    .left(px(x(day)))
                    .w(px(1.))
                    .h_full()
                    .bg(rgb(t.rule)),
            );
            day += DAY;
        }
        for (at, values) in &rec.board_columns {
            let mut y = 0.;
            let left = x(*at).max(ROOM * u);
            let right = x(*at + rec.slice).min(x(rec.strip.e));
            for (i, &n) in values.iter().enumerate() {
                if n == 0 || right <= left {
                    continue;
                }
                let h = (34. * u * n as f32 / max).max(1.);
                out.push(
                    div()
                        .absolute()
                        .left(px(left))
                        .bottom(px(y))
                        .w(px((right - left - 1.).max(1.)))
                        .h(px(h))
                        .bg(rgb(colors[i])),
                );
                y += h;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{DAY, HOUR, MIN_LEN, Part, Strip, Win, pad};

    #[test]
    fn handles_keep_the_opposite_edge_and_only_the_tail_follows() {
        let now = DAY;
        let w = Win::last(HOUR, now, 0.);
        let strip = Strip {
            tail: true,
            ..Default::default()
        }
        .around(w, now, 0., true);
        let past = strip.drag(w, Part::Box, -HOUR, now);
        assert!(!past.follow);
        let short = strip.drag(past, Part::Right, -DAY, now);
        assert_eq!(short.len, MIN_LEN);
        assert_eq!(short.range(now).0, past.range(now).0);
        let wide = strip.drag(past, Part::Left, -DAY, now);
        assert_eq!(wide.range(now).0, strip.s);
        assert!((wide.range(now).1 - past.range(now).1).abs() < 0.01);
        let tail = strip.drag(short, Part::Box, DAY, now);
        assert!(tail.follow);
        assert_eq!(tail.range(now).1, now + pad(MIN_LEN));
    }
}
