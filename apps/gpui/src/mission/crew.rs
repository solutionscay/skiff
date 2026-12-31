//! The Crew view's drawing: the grounds, the columns, the faces' lines, the
//! agents' terminals, the connectors, the panel under the canvas and the
//! search in the top bar, as `missionControl/render.ts`, `panel.ts` and
//! `styles/mission.css` of the desktop app have them.
//!
//! The world is laid out in unzoomed px. Each element stands at its place
//! times the zoom, and its text is that much bigger or smaller.
use crate::i18n;
use gpui::{
    AnyElement, Bounds, Context, FontWeight, IndentAdjustment, LineFragment, MouseButton,
    MouseDownEvent, MouseMoveEvent, PathBuilder, ScrollEvent, SharedString, TextRun, Window,
    base::{Button, Tab, Tabs},
    canvas, div, fill, font, img, phi, point, prelude::*, px, rgb, size, svg,
};
use skiff_core::session::{SessionInfo, SessionState};

use super::{
    Block, FIELD, Face, Frame, HOST_HEAD, Head, Kind, LinkState, Model, OTHER, QuietItem,
    StateLine, Tile, Which,
    grid::{self, Plan, Sizes},
    lanes,
    layout::{self, Placed, Rect},
};
use crate::{
    Workspace, face,
    face::motion::{self, Life},
    icons,
    inputs::Look,
    theme::mix,
    tree::rgba_of,
};

pub(super) const PANEL_HEAD: f32 = 20.;
/// The panel's body: 12 screen lines of 14px, and 8px above and below.
pub const PANEL_BODY: f32 = 12. * 14. + 16.;

/// The width of `text` on one line.
pub(super) fn text_w(window: &Window, text: &str, size: f32, weight: FontWeight, mono: bool) -> f32 {
    if text.is_empty() {
        return 0.;
    }
    let mut f = font(if mono { "JetBrains Mono" } else { "Inter" });
    f.weight = weight;
    let text: String = text.replace('\n', " ");
    let run = TextRun {
        len: text.len(),
        font: f,
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    f32::from(
        window
            .text_system()
            .shape_line(text.into(), px(size), &[run], None)
            .width(),
    )
}

/// The lines `text` takes in `width` px.
fn wrap_lines(window: &Window, text: &str, size: f32, weight: FontWeight, width: f32) -> usize {
    if text.is_empty() {
        return 0;
    }
    let mut f = font("Inter");
    f.weight = weight;
    let text: String = text.replace('\n', " ");
    let mut wrapper = window.text_system().line_wrapper(f, px(size));
    1 + wrapper
        .wrap_line(
            &[LineFragment::text(&text)],
            px(width.max(8.)),
            IndentAdjustment::NoIndent,
        )
        .count()
}

/// Where a head with no Skipper stands on the board: a column's name under
/// its badge, or a fleet's name on its ground.
pub fn head_box(frame: &Frame, key: &str) -> Option<Rect> {
    let h = frame.heads.get(key)?;
    let c = frame.placed.cluster(key)?.r;
    Some(if h.fleet {
        Rect {
            x: c.x + frame.placed.face / 2. + 30.,
            y: c.y + 6.,
            w: (c.w - frame.placed.face / 2. - 40.).clamp(0., 320.),
            h: 18.,
        }
    } else {
        Rect {
            x: c.x + 14.,
            y: c.y + frame.placed.name,
            w: c.w - 24.,
            h: h.h,
        }
    })
}

impl Workspace {
    // ---- Measure ----

    /// Fills the cards as the model has them now and measures them at the
    /// widths of the plan.
    pub(super) fn measure(
        &self,
        m: &Model,
        plan: &Plan,
        frame: &mut Frame,
        now: u64,
        window: &Window,
    ) -> Sizes {
        let mut sizes = Sizes::default();
        // The numbers count on from the Hosts before this one.
        let offset = frame.offset;
        let num = |id: &str| {
            frame.numbered.iter().position(|n| n == id).map_or(0, |i| offset + i + 1)
        };
        if let Some(a) = &plan.admiral
            && let Some(&i) = m.sess.get(a)
        {
            let mut f = self.face_of(m, &self.screens[i].info, num(a), now);
            // Admiral's lines stand beside the face: as wide as their text, up to 460px.
            let title = text_w(window, &f.title, 22., FontWeight::SEMIBOLD, false)
                + 22.
                + if f.num > 0 { 12. } else { 0. };
            let work = text_w(window, &f.work, 14., FontWeight::NORMAL, false);
            let state = 24. + text_w(
                window,
                &format!("{} · {}", f.state.word, f.state.notes),
                12.,
                FontWeight::NORMAL,
                false,
            );
            let w = title.max(work).max(state).min(460.).ceil();
            f.lines = (1, if f.ask { wrap_lines(window, &f.work, 14., FontWeight::NORMAL, w).min(3) } else { 1 });
            sizes.admiral = w + 6.;
            frame.faces.insert(a.clone(), f);
        }
        for c in plan.columns() {
            let text_width = c.w - 24.;
            match c.skipper.as_ref().and_then(|s| Some((s, *m.sess.get(s)?))) {
                Some((sid, i)) => {
                    let mut f = self.face_of(m, &self.screens[i].info, num(sid), now);
                    let title = if f.fleet { format!("{} {}", f.title, i18n::tr("mission.fleet")) } else { f.title.clone() };
                    let tl = wrap_lines(window, &title, 16., FontWeight::SEMIBOLD, text_width).max(1);
                    let wl = match (f.work.is_empty(), f.ask) {
                        (true, _) => 0,
                        (_, true) => wrap_lines(window, &f.work, 13., FontWeight::NORMAL, text_width).min(3),
                        _ => 1,
                    };
                    f.lines = (tl, wl);
                    let h = tl as f32 * 21. + if wl > 0 { 2. + wl as f32 * 18. } else { 0. } + 2. + 16.;
                    sizes.text.insert(c.key.clone(), h);
                    frame.faces.insert(sid.clone(), f);
                }
                None => {
                    let name = self.cluster_name(m, &c.key);
                    let lines = wrap_lines(window, &name, 16., FontWeight::SEMIBOLD, text_width).max(1);
                    sizes.text.insert(c.key.clone(), lines as f32 * 21.);
                }
            }
            let (_, tw) = grid::tile_box(c);
            for id in &c.cards {
                let Some(&i) = m.sess.get(id) else { continue };
                let mut t = self.tile(m, &self.screens[i].info, now);
                match t.kind {
                    Kind::Quiet => {
                        sizes.line.insert(id.clone());
                    }
                    kind => {
                        if kind == Kind::Working {
                            sizes.folds.insert(id.clone());
                        }
                        let most = if kind == Kind::Waiting { 4 } else { 3 };
                        t.lines = wrap_lines(window, &t.work, 13., FontWeight::NORMAL, tw - 20.).min(most);
                        let work = if t.lines > 0 { t.lines as f32 * 17. + 3. } else { 0. };
                        sizes.card.insert(id.clone(), 2. + 26. + 6. + work + 16. + 7.);
                    }
                }
                frame.tiles.insert(id.clone(), t);
            }
        }
        // The projects with nothing: their badges and names, a fleet's together after its name.
        if let Some(strip) = &plan.strip {
            let (left, top, right) = if strip.side { (24., 26., 20.) } else { (14., 12., 170.) };
            let room = (strip.w - left - right).max(120.);
            let (mut x, mut y) = (0f32, 0f32);
            let mut put = |w: f32, lead: f32, item: QuietItem, x: &mut f32, y: &mut f32| {
                let mut at = if *x > 0. { *x + lead } else { 0. };
                if at > 0. && at + w > room {
                    at = 0.;
                    *y += 30.;
                }
                frame.quiet.push(QuietItem { x: left + at, y: top + *y, ..item });
                *x = at + w;
            };
            for q in &plan.quiet {
                let mut lead = 32.;
                if let Some(f) = &q.fleet {
                    let name = f.strip_prefix("fleet:").unwrap_or(f).to_owned();
                    let w = text_w(window, &name, 12., FontWeight::MEDIUM, false);
                    let item = QuietItem { x: 0., y: 0., fleet: Some(name), project: None, name: String::new() };
                    put(w, lead, item, &mut x, &mut y);
                    lead = 20.;
                }
                for key in &q.keys {
                    let project = m.projects.get(key).copied().flatten();
                    let name = project.map(|p| self.projects[p].name.clone()).unwrap_or_default();
                    let w = 27. + text_w(window, &name, 12., FontWeight::NORMAL, false);
                    let item = QuietItem { x: 0., y: 0., fleet: None, project, name };
                    put(w, lead, item, &mut x, &mut y);
                    lead = 20.;
                }
            }
            sizes.strip = top + y + 20. + 12.;
        }
        sizes
    }

    /// The name of a cluster with no Skipper: the project's, the fleet's, or Other.
    fn cluster_name(&self, m: &Model, key: &str) -> String {
        if let Some(f) = key.strip_prefix("fleet:") {
            return f.to_owned();
        }
        match m.projects.get(key).copied().flatten() {
            Some(p) => self.projects[p].name.clone(),
            None if key == OTHER => i18n::tr("recorder.other").into(),
            None => String::new(),
        }
    }

    /// What names a column or a ground with no Skipper, once the board is placed.
    pub(super) fn place_heads(&self, m: &Model, sizes: &Sizes, placed: &Placed, frame: &mut Frame) {
        let members = |key: &str| -> Vec<&SessionInfo> {
            let of = |k: &str| m.members.get(k).cloned().unwrap_or_default();
            let ids = match m.g.fleets.iter().find(|f| f.key == key) {
                Some(f) => f.projects.iter().flat_map(|p| of(&p.key)).collect(),
                None => of(key),
            };
            ids.iter()
                .filter_map(|id| m.sess.get(id).map(|&i| &self.screens[i].info))
                .collect()
        };
        for (key, c) in &placed.clusters {
            let fleet = m.g.fleets.iter().find(|f| f.key == *key);
            let skipper = match fleet {
                Some(f) => f.skipper.is_some(),
                None => m
                    .g
                    .projects
                    .iter()
                    .chain(m.g.fleets.iter().flat_map(|f| &f.projects))
                    .find(|p| p.key == *key)
                    .is_some_and(|p| p.skipper.is_some()),
            };
            if skipper {
                continue;
            }
            let list = members(key);
            let project = m.projects.get(key).copied().flatten();
            let dim = (!list.is_empty()
                && list.iter().all(|s| s.state == SessionState::Done && !super::failed(s)))
                || m.found.as_ref().is_some_and(|f| !list.iter().any(|s| f.contains(&s.id)));
            let name = self.cluster_name(m, key);
            // The name's height is the room the grid kept for it.
            let h = if fleet.is_some() { 18. } else { sizes.text.get(key).copied().unwrap_or(21.) };
            let _ = c;
            frame.heads.insert(
                key.clone(),
                Head {
                    name,
                    fleet: fleet.is_some(),
                    waits: list.iter().filter(|s| s.state == SessionState::Waiting).count(),
                    project,
                    dim,
                    h,
                },
            );
        }
    }

    // ---- Colors ----

    /// `color-mix(in srgb, a pct%, b)`.
    fn blend(a: u32, pct: f64, b: u32) -> u32 {
        mix(b, a, pct / 100.)
    }

    /// The fill of the lit card: `--sel`.
    fn sel(&self) -> u32 {
        let t = self.tokens;
        mix(t.item, t.text, if t.light { 0.1 } else { 0.12 })
    }

    fn word_color(&self, key: &str) -> u32 {
        let t = self.tokens;
        match key {
            "needs" => t.waiting_text,
            "working" => t.working,
            "watching" => t.watch_ink(),
            "done" | "done-exited" => t.text_2,
            "failed" | "watch-failed" => t.error_text,
            "exited" => t.text_3,
            _ => t.text_dim,
        }
    }

    /// A state's mark, as the tree draws it: the skiff under way, the bell, the flag, the check.
    fn word_mark(&self, line: &StateLine, z: f32) -> Option<AnyElement> {
        let t = self.tokens;
        let (name, color) = match line.key {
            "needs" => ("bell", t.waiting),
            "working" => ("working", t.working),
            "watching" => ("waiting-on", t.watch_ink()),
            "failed" | "watch-failed" => ("failed", t.error),
            "done-exited" => ("ok", t.done),
            "done" => ("flag", t.text_3),
            "exited" => ("shell", t.text_3),
            _ => return None,
        };
        Some(
            svg()
                .path(icons::path(name))
                .size(px(12. * z))
                .flex_none()
                .text_color(rgb(color))
                .into_any_element(),
        )
    }

    /// A state in its color: the mark, the word, then the notes, quiet.
    fn state_line(&self, line: &StateLine, z: f32) -> gpui::Div {
        let t = self.tokens;
        div()
            .flex()
            .items_center()
            .gap(px(5. * z))
            .min_w_0()
            .h(px(16. * z))
            .text_size(px(12. * z))
            .line_height(px(16. * z))
            .whitespace_nowrap()
            .children(self.word_mark(line, z))
            .child(
                div()
                    .flex_none()
                    .text_color(rgb(self.word_color(line.key)))
                    .child(line.word.clone()),
            )
            .when(!line.notes.is_empty(), |d| {
                d.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(t.text_3))
                        .child(format!("· {}", line.notes)),
                )
            })
    }

    // ---- Faces ----

    /// A face on the board, `size` px, in its state. It blinks and turns as
    /// it does in each other place. Waiting, it holds a turn toward the task
    /// it waits on; done, its eyes are shut and it does not move.
    fn mission_face(&self, scope: Option<&str>, size: f32, life: Life) -> AnyElement {
        div()
            .size(px(size))
            .relative()
            .child(motion::crew_picture(self.face_spec(scope, size, life), size))
            .into_any_element()
    }

    /// The color of a fleet's ground: its Skipper's face color.
    fn ground_color(&self, fleet: &str) -> u32 {
        let stored = self.avatar_choice(fleet).and_then(|c| c.1);
        let color = face::avatar_color(fleet, stored.as_deref(), Some(self.face_theme(Some(fleet))));
        crate::theme::hex(&color).unwrap_or(self.tokens.text_3)
    }

    /// A project's badge: its icon, else its letters on its color.
    fn badge(&self, project: Option<usize>, side: f32, text: f32, radius: f32) -> AnyElement {
        let t = self.tokens;
        let p = project.map(|p| &self.projects[p]);
        let pc = self.mission_project_color(p);
        let d = div()
            .size(px(side))
            .flex_none()
            .rounded(px(radius))
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center();
        match p.and_then(|p| self.icons.get(&p.name)) {
            Some(file) => d.child(img(file.clone()).size(px(side))).into_any_element(),
            None => d
                .bg(rgb(pc))
                .font_family("JetBrains Mono")
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(text))
                .text_color(rgb(t.bg))
                .child(p.map_or("…".to_owned(), |p| p.short.clone()))
                .into_any_element(),
        }
    }

    // ---- Cards ----

    /// An agent's little terminal: the head in the project's tint, then what it is on and its state.
    fn tile_el(&self, id: &str, tile: &Tile, r: Rect, line: bool, lit: bool, z: f32) -> AnyElement {
        let t = self.tokens;
        let sel = self.sel();
        let (border, ground, head, name) = match tile.kind {
            Kind::Waiting => (
                t.waiting,
                t.waiting_bg,
                Self::blend(t.waiting, 24., t.waiting_bg),
                t.waiting_text,
            ),
            Kind::Failed => (
                Self::blend(t.error, 60., t.bg),
                if lit { sel } else { t.bg },
                Self::blend(t.error, 14., t.bg),
                t.error_text,
            ),
            Kind::Quiet => (
                if lit { t.text_3 } else { t.rule },
                if lit { sel } else { t.bg },
                if lit { sel } else { Self::blend(tile.pc, 7., t.bg) },
                t.text_2,
            ),
            Kind::Working => (
                if lit { t.text_3 } else { t.rule_strong },
                if lit { sel } else { t.bg },
                if lit && line {
                    sel
                } else {
                    Self::blend(tile.pc, 13., t.bg_panel)
                },
                t.text,
            ),
        };
        let waiting_lit = lit && tile.kind == Kind::Waiting;
        let quiet = tile.kind == Kind::Quiet;
        let head_el = div()
            .h(px(if line { r.h * z - 2. } else { 26. * z }))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(7. * z))
            .px(px(9. * z))
            .bg(rgb(head))
            .overflow_hidden()
            .child(
                svg()
                    .path(icons::path(tile.icon))
                    .size(px(14. * z))
                    .flex_none()
                    .text_color(rgb(icons::agent_color(tile.icon)))
                    .when(quiet, |d| d.opacity(0.65)),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13. * z))
                    .font_weight(if quiet {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::SEMIBOLD
                    })
                    .text_color(rgb(name))
                    .child(tile.name.clone()),
            )
            .when(line, |d| {
                // One line: the mark and the time stand at its end.
                d.child(div().flex_1())
                    .children(self.word_mark(&tile.state, z))
                    .when(!tile.at.is_empty(), |d| {
                        d.child(
                            div()
                                .flex_none()
                                .text_size(px(12. * z))
                                .text_color(rgb(t.text_3))
                                .child(tile.at.clone()),
                        )
                    })
            });
        let tile_box = div()
            .id(SharedString::from(format!("mission-tile:{id}")))
            .cursor_pointer()
            .absolute()
            .left(px(r.x * z))
            .top(px(r.y * z))
            .w(px(r.w * z))
            .h(px(r.h * z))
            .border_1()
            .when(waiting_lit, |d| d.border_2())
            .border_color(rgb(border))
            .bg(rgb(ground))
            .overflow_hidden()
            .flex()
            .flex_col()
            .when(tile.dim && !lit, |d| d.opacity(0.35))
            .child(head_el)
            .when(!line, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(3. * z))
                        .px(px(9. * z))
                        .pt(px(6. * z))
                        .pb(px(7. * z))
                        .when(tile.lines > 0, |d| {
                            d.child(
                                div()
                                    .h(px(tile.lines as f32 * 17. * z))
                                    .overflow_hidden()
                                    .text_size(px(13. * z))
                                    .line_height(px(17. * z))
                                    .text_color(rgb(if tile.kind == Kind::Waiting { t.text } else { t.text_2 }))
                                    .child(tile.work.clone()),
                            )
                        })
                        .child(self.state_line(&tile.state, z)),
                )
            });
        self.tip(
            tile_box,
            super::join(&[&tile.name, &tile.state.word, &tile.state.notes, &tile.work]),
        )
        .into_any_element()
    }

    /// Admiral's or a Skipper's lines: no box, the text on the ground.
    fn crew_el(
        &self,
        f: &Face,
        r: Rect,
        face: Rect,
        lit: bool,
        z: f32,
        route: u64,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let (title_px, title_lh, work_px, work_lh) = if f.coordinator {
            (22., 28., 14., 20.)
        } else {
            (16., 21., 13., 18.)
        };
        let badge = div()
            .flex()
            .items_center()
            .gap(px(5. * z))
            .child(
                svg()
                    .path(icons::path(f.icon))
                    .size(px(14. * z))
                    .flex_none()
                    .text_color(rgb(icons::agent_color(f.icon))),
            )
            .when(f.num > 0, |d| {
                d.child(
                    div()
                        .font_family("JetBrains Mono")
                        .text_size(px(11. * z))
                        .text_color(rgb(t.text_3))
                        .child(f.num.to_string()),
                )
            });
        let title = div()
            .flex()
            .flex_wrap()
            .items_baseline()
            .gap_x(px(4. * z))
            .text_size(px(title_px * z))
            .line_height(px(title_lh * z))
            .font_weight(FontWeight::SEMIBOLD)
            .child(div().min_w_0().child(f.title.clone()))
            .when(f.fleet, |d| {
                d.child(
                    div()
                        .text_size(px(11. * z))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(rgb(t.text_3))
                        .child(i18n::tr("mission.fleet")),
                )
            });
        let work = (!f.work.is_empty()).then(|| {
            let d = div()
                .text_size(px(work_px * z))
                .line_height(px(work_lh * z))
                .text_color(rgb(if f.ask { t.waiting_text } else { t.text_3 }));
            if f.ask {
                d.h(px(f.lines.1.max(1) as f32 * work_lh * z))
                    .overflow_hidden()
                    .child(f.work.clone())
            } else {
                d.truncate().child(f.work.clone())
            }
        });
        let (inline, foot) = if f.coordinator {
            (Some(badge), None)
        } else {
            (None, Some(badge))
        };
        let state_el = if f.state.key == "watching"
            && let Some(tip) = &f.watched_tip
        {
            let scope = f.scope.clone();
            let btn_id = SharedString::from(format!(
                "mission-watch:{route}:{}",
                scope.as_deref().unwrap_or("grand")
            ));
            let watch_btn = Button::new(btn_id)
                .focusable(false)
                .accessibility_label(f.state.word.clone())
                .line_height(phi())
                .flex_none()
                .flex()
                .items_center()
                .gap(px(5. * z))
                .h(px(16. * z))
                .text_size(px(12. * z))
                .text_color(rgb(self.word_color(f.state.key)))
                .cursor_pointer()
                .hover(|s| s.underline())
                .children(self.word_mark(&f.state, z))
                .child(f.state.word.clone())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.mission_reveal_watched(route, scope.clone(), cx);
                    window.focus(&this.focus, cx);
                    cx.notify();
                }));
            div()
                .flex()
                .items_center()
                .gap(px(5. * z))
                .min_w_0()
                .h(px(16. * z))
                .text_size(px(12. * z))
                .line_height(px(16. * z))
                .whitespace_nowrap()
                .child(self.tip(watch_btn, tip.clone()))
                .when(!f.state.notes.is_empty(), |d| {
                    d.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(t.text_3))
                            .child(format!("· {}", f.state.notes)),
                    )
                })
        } else {
            self.state_line(&f.state, z)
        };
        let text = div()
            .flex()
            .flex_col()
            .gap(px(2. * z))
            .min_w_0()
            .child(title.children(inline))
            .children(work)
            .child(state_el);
        let card = div()
            .id(SharedString::from(format!("mission-crew:{:?}", f.scope)))
            .cursor_pointer()
            .absolute()
            .left(px(r.x * z))
            .top(px(r.y * z))
            .w(px(r.w * z))
            .h(px(r.h * z))
            .when(lit, |d| d.bg(rgb(self.sel())))
            .when(f.dim && !lit, |d| d.opacity(0.35));
        let card_tip = match &f.watched_tip {
            Some(watched) => format!(
                "{}\n{watched}",
                super::join(&[&f.title, &f.state.word, &f.state.notes, &f.work])
            ),
            None => super::join(&[&f.title, &f.state.word, &f.state.notes, &f.work]),
        };
        let card = self.tip(card, card_tip);
        if f.coordinator {
            card.flex()
                .items_center()
                .child(
                    text.ml(px((face.w + 28. + 6.) * z))
                        .w(px((r.w - face.w - 44.).max(40.) * z)),
                )
                .into_any_element()
        } else {
            card.child(
                text.absolute()
                    .left(px(6. * z))
                    .top(px((face.h + 12.) * z))
                    .w(px((r.w - 6.).max(40.) * z)),
            )
            // The model's icon and the number stand at the foot of the face.
            .children(foot.map(|b| b.absolute().left(px((8. + face.w) * z)).top(px((face.h - 12.) * z))))
            .into_any_element()
        }
    }

    // ---- The canvas ----

    /// In a Host's context: its graph at zoom `z`, `dx` and `dy` px from its
    /// block's corner. The graph is in the Host's own coordinates.
    fn host_graph(&self, dx: f32, dy: f32, z: f32, route: u64, cx: &Context<Self>) -> gpui::Div {
        let t = self.tokens;
        let mi = &self.mission;
        let f = &mi.frame;
        let p = &f.placed;
        let lit = mi.lit.as_deref();
        let at = |r: Rect| {
            div()
                .absolute()
                .left(px(r.x * z))
                .top(px(r.y * z))
                .w(px(r.w * z))
                .h(px(r.h * z))
        };
        let plain = Self::blend(t.text, 4., t.bg);
        let mut world = div()
            .absolute()
            .left(px(dx * z))
            .top(px(dy * z))
            .w(px(p.w * z))
            .h(px(p.h * z));
        // A ground: one surface behind a fleet's columns, in its Skipper's color, or behind the projects in no fleet.
        for g in &p.grounds {
            let color = match &g.fleet {
                Some(fleet) => Self::blend(self.ground_color(fleet), 9., t.bg),
                None => plain,
            };
            world = world.child(at(g.r).bg(rgb(color)));
        }
        // The columns: a rule between two with no fleet, and the name of one no Skipper names.
        for (key, c) in &p.clusters {
            if c.rule {
                world = world.child(at(Rect { w: 1. / z, ..c.r }).bg(rgb(t.rule)));
            }
            let (Some(h), Some(r)) = (f.heads.get(key), head_box(f, key)) else {
                continue;
            };
            let roll = (h.waits > 0).then(|| {
                div()
                    .flex_none()
                    .text_size(px(12. * z))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(rgb(t.waiting_text))
                    .child(i18n::tn("mission.wait", h.waits as usize, &[]))
            });
            let name = div()
                .flex()
                .flex_wrap()
                .items_baseline()
                .gap_x(px(8. * z))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(t.text))
                .when(h.dim, |d| d.opacity(0.4));
            world = world.child(if h.fleet {
                at(r).child(
                    name.text_size(px(13. * z))
                        .line_height(px(18. * z))
                        .whitespace_nowrap()
                        .child(div().truncate().child(h.name.clone()))
                        .child(
                            div()
                                .text_size(px(11. * z))
                                .font_weight(FontWeight::NORMAL)
                                .text_color(rgb(t.text_3))
                                .child(i18n::tr("mission.fleet")),
                        )
                        .children(roll),
                )
            } else {
                // The badge stands where a face would.
                let badge_y = r.y - 8. - p.face / 2. - 18.;
                div()
                    .child(
                        at(Rect { x: r.x, y: badge_y, w: 36., h: 36. })
                            .when(h.dim, |d| d.opacity(0.4))
                            .child(self.badge(h.project, 36. * z, 13. * z, 6. * z)),
                    )
                    .child(
                        at(Rect { h: p.h, ..r }).child(
                            name.text_size(px(16. * z))
                                .line_height(px(21. * z))
                                .child(div().min_w_0().child(h.name.clone()))
                                .children(roll),
                        ),
                    )
            });
        }
        // The projects with nothing: badges and names. Beside the last columns, or a band of its own.
        if let (Some(r), Some(side)) = (p.strip, f.quiet.first().map(|_| p.strip.is_some())) {
            let _ = side;
            let own = !p.clusters.iter().any(|(_, c)| c.r.y < r.y + r.h && c.r.y + c.r.h > r.y && c.r.x < r.x);
            let mut strip = at(r)
                .text_size(px(12. * z))
                .line_height(px(18. * z))
                .text_color(rgb(t.text_3))
                .when(own, |d| d.bg(rgb(plain)))
                .when(!own, |d| d.border_l_1().border_color(rgb(t.rule)))
                .when(f.m.found.is_some(), |d| d.opacity(0.4));
            for q in &f.quiet {
                let item = div()
                    .absolute()
                    .left(px(q.x * z))
                    .top(px(q.y * z))
                    .h(px(20. * z))
                    .flex()
                    .items_center()
                    .gap(px(7. * z))
                    .whitespace_nowrap();
                strip = strip.child(match &q.fleet {
                    Some(name) => item
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(t.text_2))
                        .child(name.clone()),
                    None => item
                        .child(self.badge(q.project, 20. * z, 11. * z, 4. * z))
                        .child(q.name.clone()),
                });
            }
            world = world.child(strip);
        }
        // Admiral's and the Skippers' lines stand on the ground, under the connectors.
        for (id, r) in &p.cards {
            if let (Some(face), Some(fr)) = (f.faces.get(id), p.faces.get(id)) {
                world = world.child(self.crew_el(face, *r, *fr, lit == Some(id.as_str()), z, route, cx));
            }
        }
        // The connectors, in the state colors, the strongest on top.
        let links: Vec<(Vec<layout::Pt>, u32, f32, bool, f32)> = f
            .links
            .iter()
            .map(|l| {
                let color = match (l.state, l.dotted) {
                    (LinkState::Working, _) => t.working,
                    (LinkState::Failed, _) => t.error,
                    (LinkState::Waiting, _) => t.waiting,
                    (LinkState::Idle, true) => t.text_dim,
                    (LinkState::Done, true) => t.done,
                    _ => t.rule_strong,
                };
                let width = if l.dotted || l.state == LinkState::Waiting { 2. } else { 1.5 };
                (
                    lanes::rounded(&l.pts, 8.),
                    color,
                    width,
                    l.dotted,
                    if l.dim { 0.25 } else { 1. },
                )
            })
            .collect();
        world = world.child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let o = bounds.origin;
                    let to = |q: &layout::Pt| point(o.x + px(q.x * z), o.y + px(q.y * z));
                    for (pts, color, width, dotted, alpha) in &links {
                        let ink = rgba_of(*color, *alpha);
                        if !*dotted {
                            let mut path = PathBuilder::stroke(px(width * z));
                            for (i, q) in pts.iter().enumerate() {
                                if i == 0 {
                                    path.move_to(to(q));
                                } else {
                                    path.line_to(to(q));
                                }
                            }
                            if let Ok(path) = path.build() {
                                window.paint_path(path, ink);
                            }
                            continue;
                        }
                        // Round dots, 6px apart, in the child's state color.
                        let (step, r) = (6., px(width * z / 2.));
                        let mut left = 0f32;
                        for pair in pts.windows(2) {
                            let (a, b) = (pair[0], pair[1]);
                            let len = (b.x - a.x).hypot(b.y - a.y);
                            let mut d = left;
                            while d <= len && len > 0. {
                                let q = layout::Pt {
                                    x: a.x + (b.x - a.x) * d / len,
                                    y: a.y + (b.y - a.y) * d / len,
                                };
                                let c = to(&q);
                                window.paint_quad(
                                    fill(
                                        Bounds::new(point(c.x - r, c.y - r), size(r * 2., r * 2.)),
                                        ink,
                                    )
                                    .corner_radii(r),
                                );
                                d += step;
                            }
                            left = d - len;
                        }
                    }
                },
            )
            .absolute()
            .left_0()
            .top_0()
            .size_full(),
        );
        // The faces: over the connectors, under the terminals.
        for (id, fr) in &p.faces {
            let Some(face) = f.faces.get(id) else { continue };
            let life = match face.session {
                SessionState::Waiting => Life::Holding(face.look),
                SessionState::Done => Life::Shut,
                _ => Life::Awake,
            };
            world = world.child(
                at(*fr)
                    .when(face.dim && lit != Some(id.as_str()), |d| d.opacity(0.35))
                    .child(self.mission_face(face.scope.as_deref(), fr.w * z, life)),
            );
        }
        for (id, r) in &p.cards {
            if let Some(tile) = f.tiles.get(id) {
                world = world.child(self.tile_el(id, tile, *r, p.folded.contains(id), lit == Some(id.as_str()), z));
            }
        }
        // A plan: a caption above its cards. It has no pane, so it does not light.
        for pl in &p.plans {
            let done = pl.plan.cards.iter().all(|id| {
                f.m.sess.get(id).is_some_and(|&i| self.screens[i].info.state == SessionState::Done)
            });
            world = world.child(
                at(pl.r)
                    .text_size(px(11. * z))
                    .line_height(px(16. * z))
                    .text_color(rgb(t.text_3))
                    .truncate()
                    .when(done && !pl.plan.cards.is_empty(), |d| d.opacity(0.4))
                    .child(i18n::fill(i18n::tr("mission.plan"), &[("title", &(pl.plan.title).to_string()), ("done", &(pl.plan.done).to_string()), ("total", &(pl.plan.cards.len()).to_string())])),
            );
        }
        world
    }

    /// A Host's block on the canvas, with its graph. With more than one
    /// Host, or while the one Host is not up, the block has a frame and a
    /// head: the Host's icon and name, then how many of its sessions wait,
    /// or its connection's state. A Host that is not up is dim.
    fn block_el(&self, b: &Block, framed: bool, z: f32, graph: Option<gpui::Div>) -> AnyElement {
        let t = self.tokens;
        let r = b.rect;
        let id = SharedString::from(format!(
            "mission-host:{}",
            b.host.as_deref().unwrap_or_default()
        ));
        if !framed {
            return div()
                .id(id)
                .absolute()
                .left(px(r.x * z))
                .top(px(r.y * z))
                .w(px(r.w * z))
                .h(px(r.h * z))
                .children(graph)
                .into_any_element();
        }
        let status = if b.up {
            (b.waits > 0).then(|| (i18n::tn("mission.wait", b.waits as usize, &[]), t.waiting_text))
        } else {
            Some((b.status.clone(), t.text_3))
        };
        let head = div()
            .absolute()
            .left_0()
            .top_0()
            .w_full()
            .h(px(HOST_HEAD * z))
            .flex()
            .items_center()
            .gap(px(10. * z))
            .px(px(12. * z))
            .border_b_1()
            .border_color(rgb(t.rule_strong))
            .bg(rgb(t.bg_raised))
            .text_color(rgb(t.text))
            .text_size(px(13. * z))
            .font_weight(FontWeight::SEMIBOLD)
            .whitespace_nowrap()
            .child(
                svg()
                    .path(icons::path(if b.host.is_some() { "host-remote" } else { "host" }))
                    .size(px(16. * z))
                    .flex_none()
                    .text_color(rgb(t.text)),
            )
            .child(div().min_w_0().truncate().child(b.name.clone()))
            .children(status.map(|(text, ink)| {
                div()
                    .flex_none()
                    .text_size(px(12. * z))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(rgb(ink))
                    .child(text)
            }));
        // The frame is 1px outside the block, so the graph keeps its place.
        div()
            .id(id)
            .absolute()
            .left(px(r.x * z - 1.))
            .top(px(r.y * z - 1.))
            .w(px(r.w * z + 2.))
            .h(px(r.h * z + 2.))
            .border_1()
            .border_color(rgb(t.rule_strong))
            .bg(rgb(t.bg))
            .overflow_hidden()
            .when(!b.up, |d| d.opacity(0.45))
            .children(graph)
            .child(head)
            .into_any_element()
    }

    /// The canvas: each Host's block, one under the other, then the ticks
    /// and the zoom bar. Each Host draws its own graph.
    fn crew_canvas(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let blocks = std::mem::take(&mut self.mission.board.blocks);
        let (v, z) = (self.mission.v, self.mission.v.z);
        let framed = self.mission.board.framed;
        let mut world = div()
            .absolute()
            .left(px(v.x))
            .top(px(v.y))
            .w(px(self.mission.board.w * z))
            .h(px(self.mission.board.h * z));
        let shown: &Context<Self> = cx;
        for b in &blocks {
            let graph = b.route.and_then(|route| {
                self.with_host(route, |this| this.host_graph(b.dx, b.dy, z, route, shown))
            });
            world = world.child(self.block_el(b, framed, z, graph));
        }
        self.mission.board.blocks = blocks;
        let cx: &Context<Self> = cx;
        let mi = &self.mission;

        let cell = mi.canvas.clone();
        let view = cx.entity();
        let panning = mi.pan.as_ref().is_some_and(|p| p.moved);
        div()
            .id("mission-canvas")
            .flex_1()
            .min_h_0()
            .relative()
            .overflow_hidden()
            .cursor(if panning {
                gpui::CursorStyle::ClosedHand
            } else {
                gpui::CursorStyle::OpenHand
            })
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let view = view.clone();
                        let area = cell.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                            if phase == gpui::DispatchPhase::Capture
                                && event.dragging()
                                && !area.get().contains(&event.position)
                            {
                                view.update(cx, |this, cx| {
                                    if this.mission.pan.is_some() {
                                        this.mission_drag(event.position, true, cx)
                                    }
                                });
                            }
                        });
                        if cell.get() != bounds {
                            cell.set(bounds);
                            window.refresh();
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    this.mission_press(e.position);
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                this.mission_drag(e.position, e.dragging(), cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.mission_release(cx);
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.mission.pan.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                let d = e.delta.pixel_delta(px(40.));
                this.mission_wheel(e.position, f32::from(d.x), f32::from(d.y), e.modifiers);
                cx.stop_propagation();
                cx.notify();
            }))
            .child(world)
            .children(self.mission_ticks(cx))
            .child(self.zoom_bar(cx))
            .into_any_element()
    }

    /// A waiting card out of view: its name in amber at the edge of the
    /// view, toward it. A click brings it in. Two at one place stand side by side.
    fn mission_ticks(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = self.tokens;
        let mi = &self.mission;
        let (vw, vh) = mi.board.size;
        let (w, h, pad) = (180., 28., 8.);
        let mut placed: Vec<layout::Pt> = Vec::new();
        let mut out = Vec::new();
        for (id, name) in &mi.board.waiting {
            let Some(r) = mi.board.card(id) else { continue };
            let Some(mut at) = layout::edge_tick(mi.v, r, vw, vh, w, h) else {
                continue;
            };
            // The ticks stand inside the edge, left of the zoom bar.
            at.x = at.x.min(vw - w - 170.).max(pad);
            at.y = at.y.min(vh - h - pad).max(pad);
            for e in &placed {
                if (e.y - at.y).abs() < h && (e.x - at.x).abs() < w {
                    at.x = if e.x + w + pad > vw - w { pad } else { e.x + w + pad };
                }
            }
            placed.push(at);
            let target = id.clone();
            let tick = Button::new(SharedString::from(format!("mission-tick:{id}")))
                .focusable(false)
                .accessibility_label(i18n::arg("mission.waits", "name", name))
                .line_height(phi())
                .justify_start()
                .absolute()
                .left(px(at.x))
                .top(px(at.y))
                .w(px(w))
                .h(px(h))
                .flex()
                .items_center()
                .gap(px(7.))
                .px(px(10.))
                .border_1()
                .border_color(rgb(t.waiting))
                .rounded(px(6.))
                .bg(rgb(t.waiting_bg))
                .text_color(rgb(t.waiting_text))
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .child(
                    svg()
                        .path(icons::path("bell"))
                        .size(px(12.))
                        .flex_none()
                        .text_color(rgb(t.waiting_text)),
                )
                .child(div().min_w_0().truncate().child(name.clone()))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.mission_light(Some(target.clone()), true, cx);
                    cx.notify();
                }));
            out.push(self.tip(tick, i18n::arg("mission.waits", "name", name)).into_any_element());
        }
        out
    }

    /// Zoom: out, in, fit, and the level.
    fn zoom_bar(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let button = |id: &'static str, text: &'static str, tip: String, cx: &Context<Self>| {
            let d = Button::new(id)
                .focusable(false)
                .accessibility_label(tip.clone())
                .line_height(phi())
                .w(px(28.))
                .h(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .text_color(rgb(t.text_2))
                .cursor_pointer()
                .hover(|s| s.bg(t.btn_fill()))
                .child(text)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    match id {
                        "mission-zoom-out" => this.mission_zoom(1. / 1.2, None),
                        "mission-zoom-in" => this.mission_zoom(1.2, None),
                        _ => this.mission_fit(),
                    }
                    cx.notify();
                }));
            self.tip(d, tip)
        };
        div()
            .absolute()
            .right(px(8.))
            .bottom(px(8.))
            .flex()
            .border_1()
            .border_color(rgb(t.rule_strong))
            .rounded(px(6.))
            .bg(rgb(t.bg_panel))
            .overflow_hidden()
            .child(button("mission-zoom-out", "−", i18n::arg("mission.zoomOut", "key", "-"), cx))
            .child(button("mission-zoom-in", "+", i18n::arg("mission.zoomIn", "key", "="), cx))
            .child(button("mission-fit", "⌂", i18n::arg("mission.fitTip", "key", "Home"), cx))
            .child(
                div()
                    .w(px(44.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family("JetBrains Mono")
                    .text_size(px(10.))
                    .text_color(rgb(t.text_dim))
                    .child(format!("{}%", (self.mission.v.z * 100.).round())),
            )
            .into_any_element()
    }

    // ---- The panel ----

    /// The panel under the canvas: the lit card's screen and its task. Folds to a 20px rail.
    fn mission_panel(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let mi = &self.mission;
        let m = &mi.frame.m;
        let open = mi.panel_open;
        // The panel head follows app zoom, independent of the Crew canvas.
        let u = self.font_px / crate::screen::FONT_SIZE;
        let s = mi
            .lit
            .as_deref()
            .and_then(|id| m.sess.get(id))
            .map(|&i| &self.screens[i].info);
        let fold = Button::new("mission-fold")
            .focusable(false)
            .accessibility_label(i18n::tr("gpui.foldPanel"))
            .ml_auto()
            .size(px(PANEL_HEAD * u))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(t.btn_fill()))
            .child(
                svg()
                    .path(icons::path("chevron"))
                    .size(px(10. * u))
                    .text_color(rgb(t.text_3))
                    .when(!open, |d| {
                        d.with_transformation(gpui::Transformation::rotate(gpui::percentage(0.5)))
                    }),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_mission_panel(cx);
                cx.notify();
            }));
        let fold = self.tip(
            fold,
            i18n::arg("mission.foldPanel", "key", crate::keys::label_of("ledger")),
        );
        let mut head = div()
            .h(px(PANEL_HEAD * u))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8. * u))
            .px(px(12. * u))
            .text_size(px(11. * u))
            .whitespace_nowrap()
            .when(open, |d| d.border_b_1().border_color(rgb(t.rule)));
        if let Some(s) = s {
            let name = self.card_name(s);
            let project = self.session_place(s).map(|pl| self.projects[pl.project].name.clone());
            let title = match project {
                Some(p) if !s.coordinator && s.skipper.is_none() => format!("{p} · {name}"),
                _ => name,
            };
            let word = i18n::state_word(s.state);
            let note = crate::view::status_note(s).unwrap_or_default();
            let state = super::join(&[
                word,
                &note,
                &super::children_note(s),
                &self.since_text(s, super::now_ms()),
            ]);
            head = head
                // stateIcon.ts keeps the slot even when an idle session has no mark.
                .child(
                    div()
                        .w(px(18. * u))
                        .h(px(12. * u))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .children(self.state_mark(s)),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(rgb(if s.state == SessionState::Waiting {
                            t.waiting_text
                        } else {
                            t.text_dim
                        }))
                        .child(state),
                );
        }
        let mut panel = div()
            .flex_none()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(rgb(t.rule))
            .bg(rgb(t.bg_panel))
            .child(head.child(fold));
        let Some(s) = s.filter(|_| open) else {
            return panel.into_any_element();
        };
        // The session's terminal theme, as its pane shows it.
        let colors = self.term_colors(s);
        let mut screen = div()
            .flex_grow(1.)
            .flex_shrink(1.)
            .flex_basis(gpui::relative(0.6))
            .min_w_0()
            .px(px(12.))
            .py(px(8.))
            .overflow_hidden()
            .bg(rgb(colors.bg))
            .text_color(rgb(colors.fg))
            .font_family("JetBrains Mono")
            .text_size(px(10.))
            .line_height(px(14.));
        match &mi.screen {
            Ok(lines) => {
                for l in lines {
                    screen = screen.child(
                        div()
                            .h(px(14.))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .child(l.clone()),
                    );
                }
            }
            Err(note) => {
                screen = screen
                    .font_family("Inter")
                    .text_color(rgb(colors.fg))
                    .child(note.clone());
            }
        }
        let side_head = |text: &'static str, mono: String| {
            div()
                .h(px(20.))
                .flex_none()
                .flex()
                .items_center()
                .justify_between()
                .px(px(12.))
                .text_size(px(11.))
                .border_b_1()
                .border_color(rgb(t.rule))
                .child(text)
                .child(
                    div()
                        .font_family("JetBrains Mono")
                        .text_color(rgb(t.text_dim))
                        .child(mono),
                )
        };
        let none = |text: &'static str| {
            div()
                .px(px(12.))
                .py(px(6.))
                .text_size(px(12.))
                .text_color(rgb(t.text_dim))
                .child(text)
        };
        let kv = |key: String, value: String, ink: u32, mono: bool| {
            div()
                .h(px(20.))
                .flex_none()
                .flex()
                .items_center()
                .border_t_1()
                .border_color(rgb(t.rule))
                .text_size(px(11.))
                .whitespace_nowrap()
                .child(
                    div()
                        .w(px(64.))
                        .flex_none()
                        .px(px(12.))
                        .overflow_hidden()
                        .when(mono, |d| d.font_family("JetBrains Mono").text_size(px(10.)))
                        .text_color(rgb(t.text_dim))
                        .child(key),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px(px(12.))
                        .truncate()
                        .text_color(rgb(ink))
                        .child(value),
                )
        };
        let mut side = div()
            .flex_grow(1.)
            .flex_shrink(1.)
            .flex_basis(gpui::relative(0.4))
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .border_l_1()
            .border_color(rgb(t.rule));
        if s.coordinator || s.skipper.is_some() {
            let empty = Vec::new();
            let hos = if s.coordinator {
                &m.open
            } else {
                m.pane_handoffs.get(&s.id).unwrap_or(&empty)
            };
            side = side.child(side_head(i18n::tr("mission.handoffsHead"), hos.len().to_string()));
            if hos.is_empty() {
                side = side.child(none(i18n::tr("mission.noneDot")));
            }
            for &r in hos {
                let row = &m.ledger[r];
                let place = if s.coordinator {
                    row.pane_id
                        .as_deref()
                        .and_then(|p| self.screens.iter().find(|x| x.info.id == p))
                        .map_or(row.project.clone(), |x| self.card_name(&x.info))
                } else {
                    i18n::arg("mission.from", "name", &self.main_name)
                };
                side = side.child(kv(
                    row.uid.clone(),
                    format!("{} · {place}", Self::row_title(row)),
                    t.text,
                    false,
                ));
            }
        } else {
            let row = m.rows.get(&s.id).map(|&r| &m.ledger[r]);
            side = side.child(side_head(i18n::tr("mission.taskHead"), row.map(|r| r.uid.clone()).unwrap_or_default()));
            match row {
                None => side = side.child(none(i18n::tr("mission.noTask"))),
                Some(r) => {
                    let owner = match self.owner_of(&r.owner) {
                        Some(i) => self.card_name(&self.screens[i].info),
                        None if r.owner == skiff_client::ledger::GRAND => self.main_name.clone(),
                        None => r.owner.clone(),
                    };
                    let (state, need) = self.mission_state(&r.uid).unwrap_or((r.state.clone(), false));
                    let result = if r.state != "done" {
                        i18n::tr("mission.resultNotYet")
                    } else if self.mission_result(&r.uid) {
                        i18n::tr("mission.resultReady")
                    } else if r.flushed_at.is_some() {
                        i18n::tr("mission.resultFlushed")
                    } else {
                        i18n::tr("mission.resultNone")
                    };
                    let task = div()
                        .id("mission-task")
                        .size_full()
                        .overflow_scroll()
                        .track_scroll(&mi.task_scroll)
                        .px(px(12.))
                        .py(px(6.))
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .text_color(rgb(t.text_2))
                        .child(r.task.clone());
                    side = side
                        .child(
                            div()
                                .relative()
                                .flex_1()
                                .min_h_0()
                                .child(task)
                                .child(self.overlay_scrollbar_on(
                                    &mi.task_scroll,
                                    gpui::base::ScrollbarAxis::Both,
                                )),
                        )
                        .child(kv(i18n::tr("mission.owner").into(), owner, t.text, false))
                        .child(kv(
                            i18n::tr("mission.state").into(),
                            state,
                            if need { t.waiting_text } else { t.text },
                            false,
                        ))
                        .child(kv(i18n::tr("mission.result").into(), result.into(), t.text, false));
                }
            }
        }
        panel = panel.child(div().h(px(PANEL_BODY)).flex().child(screen).child(side));
        panel.into_any_element()
    }

    // ---- The board, and its search in the top bar ----

    /// The board over the tree and the panes. `None` while it is closed.
    pub fn mission_view(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.mission.open {
            return None;
        }
        let t = self.tokens;
        let crew = self.mission.which == Which::Crew;
        let body = match self.mission.which {
            Which::Crew => self.crew_canvas(cx),
            Which::Recorder => self.recorder_view(window, cx),
            Which::Schedules => self.schedules_board(window, cx),
        };
        // The panel of the lit card's Host, drawn by that Host.
        let panel = if crew {
            let board = &self.mission.board;
            let route = board.panel.and_then(|i| board.blocks.get(i)).and_then(|b| b.route);
            let shown: &Context<Self> = cx;
            let drawn =
                route.and_then(|route| self.with_host(route, |this| this.mission_panel(shown)));
            Some(match drawn {
                Some(panel) => panel,
                None => self.mission_panel(shown),
            })
        } else {
            None
        };
        Some(
            div()
                .id("mission-control")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .flex_col()
                .bg(rgb(t.bg))
                .child(body)
                .children(panel)
                .into_any_element(),
        )
    }

    /// The search and view tabs, in the top bar where the palette
    /// field sits while the board is open.
    pub fn mission_find(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let width = f32::from(window.viewport_size().width);
        let compact = width < 1050.;
        let focused = self.input_focused(FIELD);
        let tab = |id: &'static str, word: &'static str, which: Which, cx: &Context<Self>| {
            let on = self.mission.which == which;
            let color = if on { t.text } else { t.text_3 };
            let icon = match which {
                Which::Schedules => svg()
                    .path(icons::path("tab-schedules"))
                    .size(px(16.))
                    .text_color(rgb(color))
                    .into_any_element(),
                Which::Crew | Which::Recorder => {
                    let shape = if which == Which::Crew {
                        r#"<path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2M22 21v-2a4 4 0 0 0-3-3.87M16 3.13a4 4 0 0 1 0 7.75"/><circle cx="9" cy="7" r="4"/>"#
                    } else {
                        r#"<path d="M10 6h8M12 16h6M3 3v16a2 2 0 0 0 2 2h16M8 11h7"/>"#
                    };
                    let source = format!(
                        r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 24 24" fill="none" stroke="#{color:06x}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{shape}</svg>"##
                    );
                    let icon = std::sync::Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Svg, source.into_bytes()));
                    img(icon).size(px(16.)).flex_none().into_any_element()
                }
            };
            let width = if compact { 32. } else {
                text_w(window, word, 13., FontWeight::SEMIBOLD, false).ceil() + 42.
            };
            Tab::new(id)
                .selected(on)
                .accessibility_label(word)
                .when(compact, |tab| self.tip(tab, word))
                .group(id)
                .h_full()
                .flex_none()
                .px(px(2.))
                .line_height(phi())
                .cursor_pointer()
                .child(
                    div()
                        .id("fill")
                        .w(px(width))
                        .h(px(28.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(6.))
                        .text_size(px(13.))
                        .text_color(rgb(color))
                        .when(on, |d| d.bg(rgba_of(t.text, 0.10)).font_weight(FontWeight::SEMIBOLD))
                        .when(!on, |d| {
                            d.group_hover(id, |s| s.bg(t.btn_fill()).text_color(rgb(t.text)))
                        })
                        .child(icon)
                        .when(!compact, |d| d.child(word)),
                )
                // The keys stay where they are: on the board or in the search.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_mission_view(which, true, cx);
                    cx.notify();
                }))
        };
        let search = if self.mission.which == Which::Schedules {
            i18n::local("Search schedules", "Buscar programaciones", "搜索计划")
        } else {
            i18n::tr("mission.search")
        };
        let field = div()
            .id("mission-search")
            .flex_1()
            .min_w(px(64.))
            .h(px(32.))
            .flex()
            .items_center()
            .px(px(16.))
            .rounded(px(6.))
            .bg(rgba_of(t.text, if focused { 0.10 } else { 0.06 }))
            .cursor_text()
            .child(self.input_el(
                FIELD,
                Look {
                    mono: false,
                    size: 13.,
                    medium: false,
                },
                t.text,
                search,
                window,
                cx,
            ))
            .on_click(cx.listener(|this, _, _, cx| {
                if !this.input_focused(FIELD) {
                    let text = this.input_text(FIELD).to_owned();
                    this.input_open(FIELD, &text);
                    cx.notify();
                }
            }));
        let field = self.tip(field, format!("{search}  {}", crate::keys::label_of("palette")));
        div()
            .h_full()
            .w(px(680.))
            .flex_shrink(1.)
            .min_w(px(if compact { 184. } else { 460. }))
            .ml(px((width / 2. - 340. - 356.).max(0.)))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(field)
            .child(
                Tabs::new("mission-views")
                    .tab_stop(false)
                    .flex_none()
                    .flex()
                    .items_center()
                    .h_full()
                    .child(tab("mission-view-crew", i18n::tr("mission.viewCrew"), Which::Crew, cx))
                    .child(tab("mission-view-recorder", i18n::tr("mission.viewRecorder"), Which::Recorder, cx))
                    .child(tab("mission-view-schedules", i18n::tr("ledger.tabSchedules"), Which::Schedules, cx)),
            )
            .into_any_element()
    }
}
