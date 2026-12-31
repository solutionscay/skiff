//! Schedules as lanes: one lane for each Skipper, one row for each schedule,
//! on a time axis that shows one third past and two thirds future. It keeps
//! the Recorder's sizes and painted marks.
use super::{
    Action, Item, Lane, Line, Section,
    marks::{self, Blk, Kind},
};
use crate::{
    Workspace,
    i18n::{self, tr},
    icons,
    mission::{
        clock_time, now_ms,
        recorder::{
            DAY, HEAD_H, Ink, LANE_H, LANE_HEAD, NAME_W, Paint, axis_label, date_time, duration,
            local, painted, tick_step,
        },
    },
    theme::mix,
};
use gpui::{
    AnyElement, Context, FontWeight, MouseButton, SharedString, Window, base::Button, canvas, div,
    phi, prelude::*, px, rgb, svg,
};

/// The timeline of one frame: the window, and px for each ms.
#[derive(Clone, Copy)]
struct Geo {
    start: f64,
    end: f64,
    now: f64,
    tw: f32,
    name_w: f32,
    narrow: bool,
}

impl Geo {
    fn x(&self, ms: f64) -> f32 {
        ((ms - self.start) * f64::from(self.tw) / (self.end - self.start).max(1.)) as f32
    }
}

/// A window move from the bar.
#[derive(Clone, Copy)]
enum Nav {
    Earlier,
    Later,
    Day,
    Week,
    Now,
}

impl Workspace {
    pub(crate) fn mission_schedule_header(&self) -> gpui::Div {
        div()
            .flex_none()
            .min_h(px(48.))
            .px(px(16.))
            .flex()
            .items_center()
            .border_b_1()
            .border_color(rgb(self.tokens.rule))
    }

    /// A mark's words for its tooltip: the status, the time and the length.
    fn schedule_mark_title(&self, b: &Blk, now: f64) -> String {
        let status = match b.kind {
            Kind::Scheduled => tr("schedules.mark.scheduled"),
            Kind::Running => tr("schedules.stateRunning"),
            Kind::Ran => tr("schedules.mark.ran"),
            Kind::Failed => tr("schedules.stateFailed"),
            Kind::Skipped => tr("schedules.mark.skipped"),
        };
        if b.count > 1 {
            return i18n::tn(
                "schedules.mark.many",
                b.count,
                &[
                    ("status", status),
                    ("start", &date_time(b.start)),
                    ("end", &date_time(b.end)),
                ],
            );
        }
        let end = if b.kind == Kind::Running { now } else { b.end };
        let mut words = vec![status.to_owned(), date_time(b.start)];
        if end - b.start >= 1000. {
            words.push(duration(end - b.start));
        }
        words.join(" · ")
    }

    /// A row's timeline: the hatch from the pause on, then the run marks.
    fn schedule_time(&self, row: &Item, h: f32, g: Geo, cx: &Context<Self>) -> gpui::Div {
        let t = self.tokens;
        let id = format!("mission-schedule:{}:{}", row.key.route, row.key.uid);
        let (top, tall) = if h > 30. { (6., h - 13.) } else { (3., h - 7.) };
        let mut jobs: Vec<Paint> = Vec::new();
        let mut over: Vec<AnyElement> = Vec::new();
        let paint = |ink, x: f32, y: f32, w: f32, h: f32, color| Paint {
            ink,
            x,
            y,
            w,
            h,
            color,
        };
        if let Some(pause) = row.pause.filter(|_| row.paused) {
            let x0 = g.x(pause).max(0.);
            if x0 < g.tw {
                jobs.push(paint(
                    Ink::Hatch,
                    x0,
                    0.,
                    g.tw - x0,
                    h - 1.,
                    mix(t.item, t.text_3, 0.3),
                ));
                over.push(
                    self.tip(
                        div()
                            .id(SharedString::from(format!("{id}:pause")))
                            .absolute()
                            .left(px(x0))
                            .right_0()
                            .top_0()
                            .bottom_0(),
                        i18n::arg("schedules.pausedSince", "at", date_time(pause)),
                    )
                    .into_any_element(),
                );
            }
        }
        let edge = mix(t.item, t.text_3, 0.85);
        for (i, b) in marks::blocks(&row.marks, |ms| g.x(ms), g.tw)
            .iter()
            .enumerate()
        {
            let x0 = b.x0.max(0.);
            let x1 = b.x1.min(g.tw);
            // 1px between two marks that touch.
            let w = x1 - x0 - if x1 - x0 > 4. { 1. } else { 0. };
            if w <= 0. {
                continue;
            }
            match b.kind {
                Kind::Ran => jobs.push(paint(
                    Ink::Fill,
                    x0,
                    top,
                    w,
                    tall,
                    mix(t.item, t.text_3, 0.45),
                )),
                Kind::Failed => jobs.push(paint(Ink::Fill, x0, top, w, tall, t.error)),
                Kind::Running => jobs.push(paint(Ink::Fill, x0, top, w, tall, t.working)),
                Kind::Scheduled => jobs.extend([
                    paint(Ink::Fill, x0, top, w, 1., edge),
                    paint(Ink::Fill, x0, top + tall - 1., w, 1., edge),
                    paint(Ink::Fill, x0, top, 1., tall, edge),
                    paint(Ink::Fill, x0 + w - 1., top, 1., tall, edge),
                ]),
                Kind::Skipped => jobs.extend([
                    paint(Ink::Dash, x0, top, w, 1., edge),
                    paint(Ink::Dash, x0, top + tall - 1., w, 1., edge),
                    paint(Ink::Dots, x0, top, 1., tall, edge),
                    paint(Ink::Dots, x0 + w - 1., top, 1., tall, edge),
                ]),
            }
            over.push(
                self.tip(
                    div()
                        .id(SharedString::from(format!("{id}:mark:{i}")))
                        .absolute()
                        .left(px(x0))
                        .top(px(top))
                        .w(px(w))
                        .h(px(tall)),
                    self.schedule_mark_title(b, g.now),
                )
                .into_any_element(),
            );
        }
        let key = row.key.clone();
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    let board = &mut this.mission.schedules;
                    board.lit = Some(key.clone());
                    board.add = false;
                    this.input_focus = None;
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(painted(jobs))
            .children(over)
    }

    /// A schedule's line: its name cell and its timeline. `lane`: the head
    /// of a Skipper with one schedule, which shows the schedule in its own row.
    fn schedule_row(
        &self,
        row: &Item,
        lane: Option<(&Lane, AnyElement)>,
        g: Geo,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let board = &self.mission.schedules;
        let lit = !board.add && board.lit.as_ref() == Some(&row.key);
        let head = lane.is_some();
        let h = match &lane {
            Some((l, _)) if l.owner == "grand" => 56.,
            Some(_) => LANE_HEAD,
            None => LANE_H,
        };
        let state = match row.section {
            Section::Needs if row.waiting => tr("topbar.waiting"),
            Section::Needs => tr("schedules.stateFailed"),
            Section::Running => tr("schedules.stateRunning"),
            Section::Paused => tr("schedules.statePaused"),
            Section::Completed => row.section.title(),
            Section::Next => "",
        };
        let next = if row.next.is_empty() {
            String::new()
        } else {
            i18n::arg("schedules.nextAt", "at", &row.next)
        };
        let title = crate::mission::join(&[
            &row.name,
            &row.scope,
            &row.cadence,
            state,
            &row.detail,
            &next,
        ]);
        let key = row.key.clone();
        let id = format!("mission-schedule:{}:{}", key.route, key.uid);
        // The button a row always shows: Open session while it runs, Resume while paused.
        let action = match row.action {
            Action::Open => Some(Action::Open),
            _ if row.paused && row.can_resume && !row.busy => Some(Action::Resume),
            _ => None,
        }
        .filter(|_| !g.narrow);
        let dim = if row.paused { 0.6 } else { 1. };
        let words = if let Some((l, _)) = &lane {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(if row.waiting { t.waiting_text } else { t.text }))
                        .child(l.name.clone()),
                )
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(px(13.))
                        .line_height(px(17.))
                        .text_color(rgb(t.text_3))
                        .opacity(dim)
                        .child(
                            div()
                                .flex_none()
                                .text_color(rgb(t.text_2))
                                .child(row.name.clone()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .child(format!(" · {}", row.cadence)),
                        ),
                )
        } else {
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(12.))
                .opacity(dim)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.))
                        .text_color(rgb(if row.waiting {
                            t.waiting_text
                        } else {
                            t.text_2
                        }))
                        .child(row.name.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .max_w(px(190.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(rgb(t.text_3))
                        .child(row.cadence.clone()),
                )
        };
        let edit_key = key.clone();
        let edit = Button::new(format!("{id}:edit"))
            .focusable(false)
            .accessibility_label(format!(
                "{} {} · {}",
                Action::Edit.label(),
                row.name,
                row.scope
            ))
            .flex_1()
            .min_w_0()
            .h_full()
            .gap(px(12.))
            .pl(px(if head || g.narrow { 12. } else { 64. }))
            .pr(px(if action.is_some() { 8. } else { 16. }))
            .line_height(phi())
            .justify_start()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.activate_schedule(&edit_key, Action::Edit, false, cx);
                cx.notify();
            }))
            .children(lane.map(|(l, face)| {
                // The project faces are 36px: they stand in the 40px of Admiral's.
                div()
                    .flex_none()
                    .mx(px(if l.owner == "grand" { 0. } else { 2. }))
                    .child(face)
            }))
            .when(!g.narrow, |d| d.child(words));
        let name = div()
            .id(SharedString::from(format!("{id}:name")))
            .w(px(g.name_w))
            .flex_none()
            .h_full()
            .flex()
            .items_center()
            .border_r_1()
            .border_color(rgb(t.rule))
            .overflow_hidden()
            .whitespace_nowrap()
            .child(edit)
            .children(action.map(|action| {
                let key = key.clone();
                self.std_btn(format!("{id}:action"))
                    .accessibility_label(format!("{} · {}", action.label(), row.name))
                    .mr(px(12.))
                    .h(px(if head { 22. } else { 18. }))
                    .px(px(8.))
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(action.label())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.activate_schedule(&key, action, false, cx);
                        cx.notify();
                    }))
            }));
        let menu_key = key.clone();
        div()
            .id(SharedString::from(id))
            .role(gpui::Role::ListBoxOption)
            .aria_label(title.clone())
            .aria_selected(lit)
            .when(lit, |d| d.aria_active_descendant())
            .relative()
            .flex_none()
            .flex()
            .h(px(h))
            .border_b_1()
            .border_color(rgb(t.rule))
            .when(row.waiting, |d| d.bg(rgb(t.waiting_bg)))
            .when(lit && !row.waiting, |d| d.bg(t.row_sel()))
            .when(!lit && !row.waiting, |d| d.hover(|s| s.bg(t.hover())))
            .child(self.tip(name, title))
            .child(self.schedule_time(row, h, g, cx))
            .when(lit, |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(2.))
                        .bg(rgb(t.sel_bar)),
                )
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                    this.mission_schedule_menu(menu_key.clone(), e.position);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    /// The head of a Skipper with more than one schedule: its face, its name and the count.
    fn schedule_lane_head(&self, lane: &Lane, face: AnyElement, g: Geo) -> AnyElement {
        let t = self.tokens;
        let admiral = lane.owner == "grand";
        div()
            .flex_none()
            .flex()
            .h(px(if admiral { 56. } else { LANE_HEAD }))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                div()
                    .w(px(g.name_w))
                    .flex_none()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .pl(px(12.))
                    .pr(px(16.))
                    .border_r_1()
                    .border_color(rgb(t.rule))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(
                        div()
                            .flex_none()
                            .mx(px(if admiral { 0. } else { 2. }))
                            .child(face),
                    )
                    .when(!g.narrow, |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(15.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(t.text))
                                        .child(lane.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .line_height(px(17.))
                                        .text_color(rgb(t.text_3))
                                        .child(i18n::tn("schedules.count", lane.rows.len(), &[])),
                                ),
                        )
                    }),
            )
            .into_any_element()
    }

    /// The bar above the axis: the window's moves, the sum, the window and New schedule….
    fn schedule_lanes_bar(&self, width: f32, g: Geo, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let board = &self.mission.schedules;
        let narrow = g.narrow;
        let button = |nav: Nav, name: String, enabled: bool, on: bool| {
            let arrow = matches!(nav, Nav::Earlier | Nav::Later);
            let color = if !enabled {
                t.text_dim
            } else if on {
                t.text
            } else {
                t.text_3
            };
            let d = Button::new(SharedString::from(format!("schedules-{name}")))
                .focusable(false)
                .accessibility_label(name.clone())
                .disabled(!enabled)
                .line_height(phi())
                .flex_none()
                .h_full()
                .px(px(2.))
                .when(enabled, |d| d.cursor_pointer())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.input_focus = None;
                    this.schedule_nav(nav);
                    cx.notify();
                }))
                .child(
                    div()
                        .id("fill")
                        .rounded(px(6.))
                        .h(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(13.))
                        .text_color(rgb(color))
                        .when(on && enabled, |d| {
                            d.bg(t.btn_fill()).font_weight(FontWeight::SEMIBOLD)
                        })
                        .when(enabled && !on, |d| {
                            d.hover(|s| s.bg(t.btn_fill()).text_color(rgb(t.text)))
                        })
                        .when(arrow, |d| {
                            d.w(px(28.)).child(
                                svg()
                                    .path(icons::path("chevron"))
                                    .size(px(14.))
                                    .text_color(rgb(color))
                                    .with_transformation(gpui::Transformation::rotate(
                                        gpui::percentage(if matches!(nav, Nav::Earlier) {
                                            0.25
                                        } else {
                                            0.75
                                        }),
                                    )),
                            )
                        })
                        .when(!arrow, |d| {
                            d.px(px(if narrow { 4. } else { 10. })).child(name.clone())
                        }),
                );
            if arrow { self.tip(d, name) } else { d }
        };
        let running = board
            .rows
            .iter()
            .filter(|r| r.section == Section::Running || r.session.is_some())
            .count();
        let paused = board.rows.iter().filter(|r| r.paused).count();
        let sum = div()
            .flex()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .pl(px(14.))
            .text_size(px(13.))
            .text_color(rgb(t.text_3))
            .child(i18n::tn("schedules.count", board.rows.len(), &[]))
            .child(" · ")
            .child(
                div()
                    .when(running > 0, |d| {
                        d.text_color(rgb(t.working))
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .child(i18n::tn("schedules.running", running, &[])),
            )
            .child(" · ")
            .child(i18n::tn("schedules.pausedCount", paused, &[]));
        let stamp = |ms: f64| format!("{} {}", axis_label(ms, DAY, false), clock_time(ms as u64));
        let range = i18n::fill(
            tr("schedules.range"),
            &[("start", &stamp(g.start)), ("end", &stamp(g.end))],
        );
        let route = self.hosts.generation;
        let title = tr("schedules.new");
        let add = self
            .std_btn("mission-schedule-add")
            .focusable(true)
            .track_focus(board.add_focus.get_or_init(|| cx.focus_handle()))
            .tab_stop(false)
            .h(px(28.))
            .px(px(10.))
            .mr(px(4.))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(13.))
            .accessibility_label(title)
            .when(board.add, |d| {
                d.bg(t.row_sel()).border_1().border_color(rgb(t.sel_bar))
            })
            .child(
                svg()
                    .path(icons::path("plus"))
                    .size(px(14.))
                    .text_color(rgb(t.text)),
            )
            .when(width > 480., |d| d.child(format!("{title}…")))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.new_on_host(route, cx);
                cx.notify();
            }));
        div()
            .flex()
            .flex_none()
            .h(px(40.))
            .items_center()
            .bg(rgb(t.frame))
            .border_b_1()
            .border_color(rgb(t.rule))
            .px(px(8.))
            .child(button(
                Nav::Earlier,
                tr("recorder.earlier").into(),
                true,
                false,
            ))
            .child(button(
                Nav::Day,
                i18n::tn("recorder.dur.d", 1, &[]),
                true,
                !board.win.week,
            ))
            .child(button(
                Nav::Week,
                i18n::tn("recorder.dur.d", 7, &[]),
                true,
                board.win.week,
            ))
            .child(button(Nav::Later, tr("recorder.later").into(), true, false))
            .child(button(
                Nav::Now,
                tr("schedules.now").into(),
                board.win.start.is_some(),
                false,
            ))
            .when(width >= 700., |d| d.child(sum))
            .child(div().flex_1())
            .when(width >= 1000., |d| {
                d.child(
                    div()
                        .flex_none()
                        .px(px(14.))
                        .font_family("JetBrains Mono")
                        .text_size(px(13.))
                        .text_color(rgb(t.text_2))
                        .whitespace_nowrap()
                        .child(range),
                )
            })
            .when(self.schedule_unavailable().is_none(), |d| {
                d.child(self.tip(add, format!("{title} · {}", self.shown_host_name())))
            })
            .into_any_element()
    }

    fn schedule_nav(&mut self, nav: Nav) {
        let now = now_ms() as f64;
        let board = &mut self.mission.schedules;
        let win = board.win;
        board.set_win(match nav {
            Nav::Earlier => win.pan(-0.5, now),
            Nav::Later => win.pan(0.5, now),
            Nav::Day => win.span(false, now),
            Nav::Week => win.span(true, now),
            Nav::Now => marks::Win { start: None, ..win },
        });
    }

    fn schedule_lanes(&mut self, width: f32, cx: &Context<Self>) -> AnyElement {
        // Each Host draws the faces of its own Skippers.
        let heads: Vec<(u64, String, crate::face::motion::Life)> = self
            .mission
            .schedules
            .lanes
            .iter()
            .map(|l| (l.route, l.owner.clone(), l.life))
            .collect();
        let mut faces: Vec<Option<AnyElement>> = heads
            .into_iter()
            .map(|(route, owner, life)| {
                self.with_host(route, |this| {
                    if owner == "grand" {
                        this.face_as(None, 40., life)
                    } else {
                        this.face_as(Some(&owner), 36., life)
                    }
                })
            })
            .collect();
        let t = self.tokens;
        let board = &self.mission.schedules;
        let now = now_ms() as f64;
        let (start, end) = board.win.range(now);
        let narrow = width < 600.;
        let name_w = if narrow { 72. } else { NAME_W };
        let measured = f32::from(board.time.get().size.width);
        let g = Geo {
            start,
            end,
            now,
            tw: if measured > 0. {
                measured
            } else {
                (width - name_w).max(1.)
            },
            name_w,
            narrow,
        };
        let now_x = Some(g.x(now)).filter(|x| *x >= 0. && *x <= g.tw);

        // The axis: round steps, on the local hour. Its lines go down through the lanes.
        let step = tick_step(end - start);
        let (offset, _) = local(start);
        let mut axis = div().relative().flex_1().h_full().overflow_hidden();
        let mut ground: Vec<Paint> = Vec::new();
        if let Some(x) = now_x {
            ground.push(Paint {
                ink: Ink::Fill,
                x,
                y: 0.,
                w: g.tw - x,
                h: 10_000.,
                color: t.bg,
            });
        } else if start > now {
            ground.push(Paint {
                ink: Ink::Fill,
                x: 0.,
                y: 0.,
                w: g.tw,
                h: 10_000.,
                color: t.bg,
            });
        }
        let mut at = ((start + offset) / step).ceil() * step - offset;
        let mut first = true;
        while at <= end {
            ground.push(Paint {
                ink: Ink::Fill,
                x: g.x(at),
                y: 0.,
                w: 1.,
                h: 10_000.,
                color: t.rule,
            });
            axis = axis.child(
                div()
                    .absolute()
                    .left(px(g.x(at)))
                    .top_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .pl(px(6.))
                    .border_l_1()
                    .border_color(rgb(t.rule))
                    .font_family("JetBrains Mono")
                    .text_size(px(13.))
                    .text_color(rgb(t.text_3))
                    .whitespace_nowrap()
                    .child(axis_label(at, step, first)),
            );
            first = false;
            at += step;
        }
        let cell = board.time.clone();
        let head = div()
            .h(px(HEAD_H))
            .flex_none()
            .flex()
            .bg(rgb(t.head))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                div()
                    .w(px(name_w))
                    .flex_none()
                    .h_full()
                    .border_r_1()
                    .border_color(rgb(t.rule)),
            )
            .child(
                axis.child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, _| {
                            if cell.get() != bounds {
                                cell.set(bounds);
                                window.refresh();
                            }
                        },
                    )
                    .absolute()
                    .size_full(),
                ),
            );

        let mut lines: Vec<AnyElement> = Vec::new();
        for line in &board.lines {
            lines.push(match line {
                Line::Host(i) => match self.mission.board.blocks.get(*i) {
                    Some(block) => self.recorder_host_head(block, 0, now_x.map(|x| name_w + x)),
                    None => continue,
                },
                Line::Fault(message) => div()
                    .flex_none()
                    .px(px(16.))
                    .py(px(6.))
                    .bg(rgb(t.item))
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .text_size(px(13.))
                    .text_color(rgb(t.error_text))
                    .child(message.clone())
                    .into_any_element(),
                Line::Lane(l) => {
                    let lane = &board.lanes[*l];
                    let Some(face) = faces.get_mut(*l).and_then(Option::take) else {
                        continue;
                    };
                    if lane.rows.len() == 1 {
                        self.schedule_row(&board.rows[lane.rows.start], Some((lane, face)), g, cx)
                    } else {
                        self.schedule_lane_head(lane, face, g)
                    }
                }
                Line::Row(i) => self.schedule_row(&board.rows[*i], None, g, cx),
            });
        }
        if board.rows.is_empty() && board.lines.is_empty() {
            lines.push(
                div()
                    .flex_none()
                    .px(px(16.))
                    .py(px(8.))
                    .text_size(px(13.))
                    .text_color(rgb(t.text_3))
                    .child(if board.query.is_empty() {
                        tr("schedules.none")
                    } else {
                        i18n::local(
                            "No matching schedules.",
                            "No hay programaciones coincidentes.",
                            "没有匹配的计划。",
                        )
                    })
                    .into_any_element(),
            );
        }
        let body = div()
            .id("mission-schedule-list")
            .role(gpui::Role::ListBox)
            .aria_label(tr("ledger.tabSchedules"))
            .track_focus(board.list_focus.get_or_init(|| cx.focus_handle()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.mission.schedules.add = false;
                    cx.notify();
                }),
            )
            .absolute()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&board.scroll)
            .flex()
            .flex_col()
            .children(lines);
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(t.item))
            .line_height(phi())
            .text_size(px(14.))
            .text_color(rgb(t.text))
            .map(|d| self.schedule_keys(d, cx))
            .child(self.schedule_lanes_bar(width, g, cx))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(head)
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .overflow_hidden()
                            // Under the lanes: the future's ground and the axis lines.
                            .child(
                                div()
                                    .absolute()
                                    .left(px(name_w))
                                    .right_0()
                                    .top_0()
                                    .bottom_0()
                                    .overflow_hidden()
                                    .child(painted(ground)),
                            )
                            .child(body)
                            .child(self.thin_scrollbar(&board.scroll)),
                    )
                    // The now line crosses the axis and every lane.
                    .children(now_x.map(|x| {
                        div()
                            .absolute()
                            .left(px(name_w + x))
                            .top_0()
                            .bottom_0()
                            .w(px(1.))
                            .bg(rgb(t.text))
                    })),
            )
            .into_any_element()
    }

    pub(in crate::mission) fn schedules_board(
        &mut self,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let width = f32::from(window.viewport_size().width);
        let sheet = self.mission_schedule_sheet(window, cx);
        let sheet_width = if sheet.is_none() {
            0.
        } else if width < 900. {
            width
        } else {
            480.
        };
        let lanes = (width > sheet_width).then(|| self.schedule_lanes(width - sheet_width, cx));
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .children(lanes)
            .when_some(sheet, |d, sheet| {
                d.child(
                    div()
                        .w(px(sheet_width))
                        .flex_none()
                        .h_full()
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .bg(rgb(self.tokens.bg_panel))
                        .when(width > sheet_width, |d| {
                            d.border_l_1().border_color(rgb(self.tokens.rule_strong))
                        })
                        .child(sheet),
                )
            })
            .into_any_element()
    }
}
