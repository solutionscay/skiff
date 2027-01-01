//! The Ledger panel: a 28px rail at the right edge with the fold chevron,
//! the views (Tasks, Schedules, Changes, Files) as vertical tabs and the
//! amber count. Open, the view shows at the left of the rail: a 40px head
//! with the view's word and controls, then its rows. Folded, only the rail
//! shows. A window too narrow for the open panel lets it cover the panes.
use crate::i18n;
use std::collections::HashSet;
use gpui::{
    Animation, AnimationExt, AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement,
    MouseButton, ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled,
    Transformation,
    Axis,
    base::{Button, Tab as KitTab, Tabs},
    div, phi,
    prelude::FluentBuilder,
    px, rgb, svg,
};

use super::{
    FADE, Item, Line, MOVE, Mark, Projection, RAIL, Sched, Stop, Tab, model::St, model::Target,
};
use crate::{
    Keys, Workspace, icons, theme,
    tree::rgba_of,
};

/// `--motion-ease` of the desktop app: cubic-bezier(.2, .6, .2, 1).
fn ease(t: f32) -> f32 {
    let curve = |s: f32, p1: f32, p2: f32| {
        3. * (1. - s) * (1. - s) * s * p1 + 3. * (1. - s) * s * s * p2 + s * s * s
    };
    let (mut low, mut high) = (0_f32, 1_f32);
    for _ in 0..16 {
        let mid = (low + high) / 2.;
        if curve(mid, 0.2, 0.2) < t {
            low = mid;
        } else {
            high = mid;
        }
    }
    curve((low + high) / 2., 0.6, 1.)
}

/// The height of a view's tab on the rail. The whole tab takes a click.
const TAB: f32 = 40.;

/// A quarter turn, for the chevron.
const TURN: f32 = std::f32::consts::FRAC_PI_2;

impl Workspace {
    /// The control has the keys: Tab went to it.
    pub(crate) fn stop_on(&self, stop: Stop) -> bool {
        if self.mission.open {
            return self.mission_schedule_stop() == Some(stop);
        }
        self.keys == Keys::Ledger && self.ledger.stop == Some(stop)
    }

    /// The fold chevron: it points right in the open panel and left on the rail.
    fn fold_button(&self, cx: &Context<Self>) -> Button {
        let t = self.tokens;
        let folded = self.ledger_railed();
        let what = if folded {
            i18n::tr("ledger.show")
        } else {
            i18n::tr("ledger.hide")
        };
        let key = crate::keys::label_of("ledger");
        let tip = if key.is_empty() {
            what.to_owned()
        } else {
            format!("{what} ({key})")
        };
        let button = Button::new("lg-fold")
            .focusable(false)
            .accessibility_label(what)
            .w(px(RAIL))
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_color(rgb(t.text_3))
            .hover(|s| s.bg(t.hover()).text_color(rgb(t.text)))
            .child(
                svg()
                    .path(icons::path("chevron"))
                    .size(px(12.))
                    .text_color(rgb(t.text_3))
                    .with_transformation(Transformation::rotate(gpui::radians(if folded {
                        TURN
                    } else {
                        -TURN
                    }))),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_ledger();
                cx.notify();
            }));
        self.tip(button, tip)
    }

    /// The rail: the chevron that folds or opens the panel, the views, and
    /// the amber count of the tasks that need the person.
    fn ledger_rail(&self, need: usize, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let words = i18n::tn("ledger.tasksNeedYou", need, &[]);
        let count = Button::new("lg-rail-need")
            .focusable(false)
            .accessibility_label(words.clone())
            .line_height(phi())
            .w_full()
            .mt(px(8.))
            .py(px(4.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.))
            .cursor_pointer()
            .font_family("JetBrains Mono")
            .text_size(px(11.))
            .text_color(rgb(t.waiting_text))
            .hover(|s| s.bg(t.hover()))
            .child(div().size(px(6.)).rounded_full().bg(rgb(t.waiting)))
            .child(need.to_string())
            .on_click(cx.listener(|this, _, window, cx| {
                this.ledger_press(Stop::Need, window, cx);
                cx.notify();
            }));
        let tabs = self.rail_tabs();
        let n = tabs.len();
        let strip = Tabs::new("lg-tabs")
            .axis(Axis::Vertical)
            .tab_stop(false)
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(6.))
            .gap(px(4.))
            .children(
                tabs.into_iter()
                    .enumerate()
                    .map(|(i, tab)| self.ledger_tab_el(tab, i + 1, n, cx)),
            );
        div()
            .id("ledger-rail")
            .w(px(RAIL))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .bg(rgb(t.item))
            .child(
                div()
                    .w_full()
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .child(self.fold_button(cx)),
            )
            .child(strip)
            .when(need > 0, |d| d.child(self.tip(count, words)))
            .into_any_element()
    }

    /// One view on the rail: its 16px icon. Its word is the tab's name and tooltip.
    fn ledger_tab_el(&self, tab: Tab, at: usize, of: usize, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let (id, icon, key) = match tab {
            Tab::Tasks => ("lg-tab-tasks", "tab-tasks", None),
            Tab::Schedules => ("lg-tab-schedules", "tab-schedules", None),
            Tab::Changes => ("lg-tab-changes", "changes", Some("project-changes")),
            Tab::Files => ("lg-tab-files", "files", Some("project-files")),
        };
        let word = tab.word();
        let on = self.ledger.tab == tab && !self.ledger_railed();
        let fill = rgba_of(t.text, if on { 0.14 } else { 0.06 });
        let stop = tab.stop();
        let tip = match key.map(crate::keys::label_of).filter(|k| !k.is_empty()) {
            Some(k) => format!("{word} ({k})"),
            None => word.to_owned(),
        };
        // Changes: the changed files of every worktree of the project.
        let badge = self.rail_badge(tab);
        let name = match badge {
            Some(1) => format!(
                "{word}, {}",
                i18n::local("1 changed file", "1 archivo cambiado", "1 个已更改文件")
            ),
            Some(n) => format!(
                "{word}, {}",
                i18n::fill(
                    i18n::local(
                        "{count} changed files",
                        "{count} archivos cambiados",
                        "{count} 个已更改文件"
                    ),
                    &[("count", &n.to_string())]
                )
            ),
            None => word.to_owned(),
        };
        let el = KitTab::new(id)
            .selected(on)
            .accessibility_label(name)
            .set_position(at, of)
            .group(id)
            .relative()
            .w(px(RAIL))
            .h(px(TAB))
            .flex_none()
            .cursor_pointer()
            .children(badge.map(|n| {
                div()
                    .absolute()
                    .top(px(3.))
                    .right(px(3.))
                    .min_w(px(16.))
                    .h(px(14.))
                    .px(px(3.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.))
                    .bg(rgb(t.rule_strong))
                    .font_family("JetBrains Mono")
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(10.))
                    .text_color(rgb(t.text))
                    .child(if n > 99 { "99+".to_owned() } else { n.to_string() })
            }))
            .child(
                div()
                    .size(px(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(theme::CONTROL_RADIUS))
                    .when(on, |d| d.bg(fill))
                    .when(!on, |d| d.group_hover(id, |s| s.bg(fill)))
                    // The ring shows after keyboard use only.
                    .when(self.kbd && self.stop_on(stop), |d| {
                        d.border_1().border_color(rgb(t.text_3))
                    })
                    .child(
                        svg()
                            .path(icons::path(icon))
                            .size(px(16.))
                            .flex_none()
                            .text_color(rgb(if on { t.text } else { t.text_3 })),
                    ),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.kbd = false;
                this.ledger_press(stop, window, cx);
                cx.notify();
            }));
        self.tip(el, tip).into_any_element()
    }

    /// The head: the view's word and count, the scope button, the count
    /// that needs the person, and "+" on Schedules.
    fn ledger_head(&self, view: &Projection, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let schedules = self.ledger.tab == Tab::Schedules;
        let need = view.need;
        let count = if schedules {
            self.shown_schedules().len()
        } else {
            view.units
        };
        // The scope takes the remaining space down to one ellipsis.
        let title = div()
            .flex_initial()
            .when(self.workspace.is_none(), |d| d.flex_auto())
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(t.text))
                    .child(self.ledger.tab.word()),
            )
            .child(
                div()
                    .flex_none()
                    .font_family("JetBrains Mono")
                    .text_size(px(11.))
                    .text_color(rgb(t.text_dim))
                    .child(count.to_string()),
            );
        let mut head = div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .pl(px(16.))
            .pr(px(6.))
            .text_size(px(13.))
            .child(title);
        // The workspace's work, or All work. A click switches.
        if let Some(d) = &self.workspace {
            let name = crate::workspace::name_of(&d.path);
            let all = self.ledger.all_work;
            let tip = if all {
                i18n::arg("ledger.allWorkTip", "name", &name)
            } else {
                i18n::arg("ledger.workspaceTip", "name", &name)
            };
            let button = Button::new("lg-scope")
                .focusable(false)
                .line_height(phi())
                .h(px(24.))
                .px(px(8.))
                .min_w_0()
                .max_w(px(96.))
                .flex()
                .items_center()
                .rounded(px(theme::CONTROL_RADIUS))
                .cursor_pointer()
                .text_size(px(12.))
                .text_color(rgb(t.text_2))
                .bg(t.btn_fill())
                .hover(|s| s.bg(rgba_of(t.text, 0.14)))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(if all { i18n::tr("ledger.allWork").to_owned() } else { name }),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.ledger_press(Stop::Scope, window, cx);
                    cx.notify();
                }));
            head = head.child(
                div()
                    .flex()
                    .flex_1()
                    .min_w(px(32.))
                    .justify_end()
                    .child(self.tip(button, tip)),
            );
        }
        if need > 0 {
            let words = i18n::tn("ledger.needsYou", need as usize, &[]);
            // Beside "+" the count stands alone, with its dot.
            let button = Button::new("lg-need")
                .focusable(false)
                .line_height(phi())
                .h(px(28.))
                .min_w(px(24.))
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(px(5.))
                .cursor_pointer()
                .text_size(px(13.))
                .text_color(rgb(t.waiting_text))
                .hover(|s| s.underline())
                .when(schedules, |d| {
                    d.child(div().size(px(6.)).flex_none().rounded_full().bg(rgb(t.waiting)))
                })
                .child(div().min_w_0().truncate().child(if schedules {
                    need.to_string()
                } else {
                    words.clone()
                }))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.ledger_press(Stop::Need, window, cx);
                    cx.notify();
                }));
            let tip = if schedules {
                words
            } else {
                i18n::tr("ledger.firstNeed").to_owned()
            };
            head = head.child(self.tip(button, tip));
        }
        if schedules {
            let add = self
                .icon_btn("lg-add", "plus", i18n::tr("gpui.newSchedule"), 12., (24., 24.))
                .w(px(24.))
                .h(px(28.))
                .when(self.stop_on(Stop::Add), |d| {
                    d.border_1().border_color(rgb(t.text_3))
                });
            head = head.child(self.tip(add, i18n::tr("gpui.newSchedule")).on_click(cx.listener(
                |this, _, window, cx| {
                    this.ledger_press(Stop::Add, window, cx);
                    cx.notify();
                },
            )));
        }
        head.into_any_element()
    }

    /// The mark column: a state's icon, a Skipper's face or a project's
    /// letters, each in the middle of the same 20px.
    fn ledger_mark(&self, l: &Line) -> AnyElement {
        let t = self.tokens;
        let slot = div()
            .size(px(20.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .when(l.fin, |d| d.opacity(0.6));
        match &l.mark {
            Mark::Face(scope) => slot.child(self.face(Some(scope), 20.)).into_any_element(),
            Mark::Tag(name) => {
                let p = self.projects.iter().find(|p| p.name == *name);
                let pc = self.project_color(p);
                slot.child(
                    div()
                        .w(px(20.))
                        .h(px(16.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgba_of(pc, 0.14))
                        .font_family("JetBrains Mono")
                        .text_size(px(9.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(pc))
                        .child(p.map(|p| p.short.clone()).unwrap_or_default()),
                )
                .into_any_element()
            }
            Mark::State(name) => {
                let (icon, color) = match *name {
                    "failed" => ("failed", t.error_text),
                    "working" => ("working", t.working),
                    "needs" => ("bell", t.waiting),
                    "done" => ("flag", t.text_3),
                    "closed" => ("ok", t.text_dim),
                    // Not started: a hollow dot.
                    _ => {
                        return slot
                            .child(
                                div()
                                    .size(px(8.))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(rgb(t.text_dim)),
                            )
                            .into_any_element();
                    }
                };
                slot.child(
                    svg()
                        .path(icons::path(icon))
                        .size(px(14.))
                        .text_color(rgb(color)),
                )
                .into_any_element()
            }
        }
    }

    fn lit_ledger_row(&self) -> Option<&str> {
        if self.keys == Keys::Ledger && self.ledger.stop.is_none() {
            self.ledger.lit.as_deref()
        } else {
            None
        }
    }

    /// One 28px line: the mark, the title, the pane name, the count, the icon.
    /// `ghost`: the row left the list. It shows while it fades out, and takes no press.
    fn ledger_line(
        &self,
        l: &Line,
        child: Option<&str>,
        watched: bool,
        ghost: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let route = self.hosts.generation;
        let generation = self.ledger.generation;
        let keys = self.keys == Keys::Ledger && self.ledger.stop.is_none();
        let lit = !ghost && self.lit_ledger_row() == Some(l.uid.as_str());
        // The child pane on screen: the 2px bar, no tint.
        let shown = l.pane.as_deref().is_some_and(|p| Some(p) == child);
        let click = l
            .click
            .clone()
            .filter(|_| !ghost)
            .filter(|c| matches!(c, Target::Result(_)) || self.target_session(c).is_some());
        let indent = 12. + 20. * f32::from(l.depth);
        let strong_amber = theme::mix(t.item, t.waiting, 0.32);
        let title_color = if l.fin {
            t.text_dim
        } else if l.need || l.head || lit || shown {
            t.text
        } else if matches!(l.st, St::Pending | St::Done) {
            t.text_3
        } else {
            t.text_2
        };
        let mut row = div()
            .id(SharedString::from(format!(
                "{}:{}",
                if ghost { "lg-ghost" } else { "lg" },
                l.uid
            )))
            .when(!ghost, |d| {
                let name = [l.title.as_str(), &l.label, l.count.as_deref().unwrap_or("")]
                    .into_iter()
                    .filter(|word| !word.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                d.role(gpui::Role::ListBoxOption)
                    .aria_label(name)
                    .aria_selected(lit)
                    .when(lit, |d| d.aria_active_descendant())
            })
            .h(px(28.))
            .flex_none()
            .relative()
            .flex()
            .items_center()
            .text_size(px(13.));
        let bar = |d: Stateful<Div>, color: u32| d.border_l_2().border_color(rgb(color));
        row = if l.need {
            let fill = if lit || shown && !keys {
                strong_amber
            } else {
                t.waiting_bg
            };
            bar(row.bg(rgb(fill)), t.waiting)
        } else if lit {
            bar(row.bg(t.row_sel()), t.sel_bar)
        } else if shown {
            bar(row, t.sel_bar)
        } else {
            row
        };
        if click.is_some() {
            row = row.cursor_pointer();
            if !l.need && !lit {
                row = row.hover(|s| s.bg(t.hover()));
            }
        }
        let mut body = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(if l.need || lit || shown { indent - 2. } else { indent }))
            // Leave space for the sibling action over the right edge.
            .pr(px(if l.icon.is_some() { 16. + 20. + 8. } else { 16. }))
            .child(self.ledger_mark(l))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(title_color))
                    .when(l.head, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .child(l.title.clone()),
            );
        if watched {
            // A project tag or handoff face occupies the usual state slot.
            if l.st == St::Sent && matches!(l.mark, Mark::Tag(_) | Mark::Face(_)) {
                body = body.child(
                    svg()
                        .path(icons::path("working"))
                        .size(px(12.))
                        .flex_none()
                        .text_color(rgb(t.working)),
                );
            }
            let clock = div()
                .id(SharedString::from(format!("lg-watch:{}", l.uid)))
                .flex_none()
                .flex()
                .items_center()
                .child(
                    svg()
                        .path(icons::path("waiting-on"))
                        .size(px(12.))
                        .flex_none()
                        .text_color(rgb(t.watch_ink())),
                );
            body = body.child(if ghost {
                clock.into_any_element()
            } else {
                self.tip(clock, i18n::watching_word()).into_any_element()
            });
        }
        if !l.label.is_empty() {
            // The pane name gives way first. A word that says what the row needs stays whole.
            body = body.child(
                div()
                    .when(l.need, |d| d.flex_none())
                    .when(!l.need, |d| d.min_w(px(28.)).max_w(px(140.)))
                    .truncate()
                    .text_size(px(11.))
                    .when(self.ledger.tab == Tab::Schedules, |d| {
                        d.font_family("JetBrains Mono")
                    })
                    .text_color(rgb(if matches!(l.mark, Mark::State("failed")) {
                        t.error_text
                    } else if l.need {
                        t.waiting_text
                    } else {
                        t.text_dim
                    }))
                    .child(l.label.clone()),
            );
        }
        if let Some(count) = &l.count {
            body = body.child(
                div()
                    .flex_none()
                    .min_w(px(20.))
                    .text_size(px(11.))
                    .text_color(rgb(if l.fin { t.text_dim } else { t.text_3 }))
                    .child(count.clone()),
            );
        }
        // A small icon at the right edge, only when it applies. Every row
        // keeps its room, so the pane names line up. A count takes the room
        // of a missing icon.
        if l.icon.is_none() && l.count.is_none() && self.ledger.tab == Tab::Tasks {
            body = body.child(div().w(px(20.)).flex_none());
        }
        row = if let Some(target) = click {
            let action = match &target {
                Target::Result(_) => i18n::tr("ledger.openResult"),
                _ => i18n::tr("ledger.openPane"),
            };
            row.child(
                Button::new("lg-primary")
                    .focusable(false)
                    .accessibility_label(format!("{action} {}", l.title))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(body)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.hosts.generation != route || this.ledger.generation != generation {
                            return;
                        }
                        this.ledger_open(target.clone(), cx);
                        window.focus(&this.focus, cx);
                        cx.notify();
                    })),
            )
        } else {
            row.child(body)
        };
        if let Some(icon) = &l.icon
            && !ghost
        {
            let (glyph, tip) = match icon {
                Target::Result(_) => ("ledger-result", i18n::tr("ledger.openResult")),
                _ => ("ledger-pane", i18n::tr("ledger.openPane")),
            };
            let target = icon.clone();
            let button = self
                .icon_btn(
                    SharedString::from(format!("lg-ico:{}", l.uid)),
                    glyph,
                    tip,
                    9.,
                    (24., 24.),
                )
                .w(px(24.))
                .h(px(28.))
                .absolute()
                .right(px(16.))
                .top_0();
            row = row.child(self.tip(button, tip).on_click(cx.listener(
                move |this, _, _, cx| {
                    cx.stop_propagation();
                    if this.hosts.generation != route || this.ledger.generation != generation {
                        return;
                    }
                    this.ledger_open(target.clone(), cx);
                    cx.notify();
                },
            )));
        }
        // The count was pressed: a tint over the row that goes out.
        if let Some((uid, seq, at)) = &self.ledger.flash
            && !ghost
            && *uid == l.uid
            && at.elapsed() < MOVE * 3
        {
            row = row.child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(rgba_of(t.project_default, 0.22))
                    .with_animation(
                        SharedString::from(format!("lg-flash:{seq}")),
                        Animation::new(MOVE).with_easing(ease),
                        |d, delta| d.opacity(1. - delta),
                    ),
            );
        }
        row.into_any_element()
    }

    pub(crate) fn series_lead(&self, owner: Option<&str>, project: Option<&str>) -> AnyElement {
        let t = self.tokens;
        match owner {
            Some(super::GRAND) => self.face(None, 48.),
            Some(scope) => self.face(Some(scope), 48.),
            None => {
                let p = project.and_then(|n| self.projects.iter().find(|p| p.name == n));
                let pc = self.project_color(p);
                let tile = div()
                    .size(px(40.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .justify_center();
                div()
                    .size(px(48.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(match p {
                        Some(p) => tile
                            .bg(rgba_of(pc, 0.14))
                            .font_family("JetBrains Mono")
                            .text_size(px(15.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(pc))
                            .child(p.short.clone()),
                        None => tile.bg(t.hover()).child(
                            svg()
                                .path(icons::path("shell"))
                                .size(px(20.))
                                .text_color(rgb(t.text_3)),
                        ),
                    })
                    .into_any_element()
            }
        }
    }

    fn series_parts(&self, s: &skiff_client::schedule::Summary) -> (String, u32, &'static str) {
        let t = self.tokens;
        let next = s
            .schedule
            .next_at
            .as_deref()
            .and_then(super::series::countdown)
            .or_else(|| s.next.clone());
        let waiting = self.schedule_session(s).is_some_and(|(_, state)| {
            state == skiff_core::session::SessionState::Waiting
        });
        if waiting {
            (i18n::tr("topbar.waiting").to_owned(), t.waiting_text, "bell")
        } else if s.open {
            (i18n::tr("schedules.stateRunning").to_owned(), t.working, "working")
        } else if matches!(s.schedule.stop_reason.as_deref(), Some("goal" | "limit")) {
            (i18n::local("Completed", "Finalizadas", "已完成").to_owned(), t.text_3, "ok")
        } else if matches!(s.schedule.stop_reason.as_deref(), Some("failures" | "error")) {
            (i18n::tr("schedules.stateFailed").to_owned(), t.error_text, "failed")
        } else if s.schedule.paused_at.is_some() {
            (i18n::tr("schedules.statePaused").to_owned(), t.text_dim, "pause")
        } else if s.schedule.continuous && s.last != Some("failed") {
            (i18n::local("Continuous", "Continua", "连续运行").to_owned(), t.text_3, "none")
        } else if s.last == Some("failed") {
            (
                next.map_or_else(|| i18n::tr("schedules.stateFailed").to_owned(), |at| format!("{} · {}", i18n::tr("schedules.stateFailed"), i18n::arg("schedules.nextAt", "at", at))),
                t.error_text,
                "failed",
            )
        } else {
            (
                next.map(|at| i18n::arg("schedules.nextAt", "at", &at)).unwrap_or_default(),
                t.text_3,
                if s.last == Some("succeeded") {
                    "ok"
                } else {
                    "none"
                },
            )
        }
    }

    /// The mark of a schedule that runs, waits, failed, ended or is paused.
    /// A schedule that only waits for its next time has none.
    fn series_mark(&self, s: &skiff_client::schedule::Summary) -> Option<AnyElement> {
        let (state, color, icon) = self.series_parts(s);
        let plain = !s.open
            && icon != "bell"
            && s.schedule.stop_reason.is_none()
            && s.schedule.paused_at.is_none()
            && s.last != Some("failed");
        (!plain).then(|| {
            let mark = div()
                .id(SharedString::from(format!("schedule-mark:{}", s.schedule.uid)))
                .child(self.series_icon(icon, color));
            self.tip(mark, state).into_any_element()
        })
    }

    fn series_icon(&self, icon: &str, color: u32) -> AnyElement {
        match icon {
            "none" => div()
                .size(px(8.))
                .mx(px(2.))
                .rounded_full()
                .border_1()
                .border_color(rgb(color))
                .into_any_element(),
            "pause" => div()
                .mx(px(4.))
                .w(px(5.))
                .h(px(9.))
                .border_l_2()
                .border_r_2()
                .border_color(rgb(color))
                .into_any_element(),
            icon => svg()
                .path(icons::path(icon))
                .size(px(12.))
                .flex_none()
                .text_color(rgb(color))
                .into_any_element(),
        }
    }

    pub(crate) fn series_state(&self, s: &skiff_client::schedule::Summary) -> AnyElement {
        let (state, color, icon) = self.series_parts(s);
        let mark = self.series_icon(icon, color);
        let line = div()
            .id(SharedString::from(format!(
                "schedule-state:{}",
                s.schedule.uid
            )))
            .flex()
            .items_center()
            .gap(px(4.))
            .text_size(px(if self.ledger.editor.page().is_some() {
                13.
            } else {
                12.
            }))
            .line_height(px(18.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(color))
            .child(mark)
            .child(div().truncate().child(state));
        let at = s
            .schedule
            .next_at
            .as_deref()
            .filter(|_| s.schedule.paused_at.is_none())
            .and_then(|at| crate::settings::schedules::date_time(at, !crate::timeset::hour12()));
        line.when_some(at, |d, at| self.tip(d, at))
            .into_any_element()
    }

    pub(crate) fn series_more(&self, uid: &str, all: bool, cx: &Context<Self>) -> AnyElement {
        let id = uid.to_owned();
        self.icon_btn(
            format!("lg-more:{id}"),
            "more",
            i18n::tr("gpui.scheduleMenu"),
            16.,
            (24., 24.),
        )
        .when(!all && self.stop_on(Stop::More), |d| {
            d.border_1().border_color(rgb(self.tokens.text_3))
        })
        .on_click(cx.listener(move |this, e: &gpui::ClickEvent, _, cx| {
            cx.stop_propagation();
            this.schedule_menu(&id, e.position(), all);
            cx.notify();
        }))
        .into_any_element()
    }

    /// The head of a Skipper with more than one schedule: its face, its name
    /// and the count. The name column of Mission control's lanes draws the same.
    fn schedule_head(&self, owner: &str, count: usize) -> AnyElement {
        let (name, life) = self.schedule_lane(owner);
        div()
            .id(SharedString::from(format!("lg-lane:{owner}")))
            .role(gpui::Role::Heading)
            .aria_label(format!("{name} · {}", i18n::tn("schedules.count", count, &[])))
            .h(px(Self::lane_head_height(owner)))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(12.))
            .pl(px(12.))
            .pr(px(16.))
            .overflow_hidden()
            .whitespace_nowrap()
            .child(self.lane_face(owner, life))
            .child(self.lane_words(&name, false, self.lane_count(count)))
            .into_any_element()
    }

    /// A schedule in the Schedules tab. With `head`, its Skipper has no
    /// other schedule: the Skipper's head is its row.
    fn schedule_line(
        &self,
        s: &skiff_client::schedule::Summary,
        head: Option<&str>,
        lit: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let dim = if s.schedule.paused_at.is_some() { 0.6 } else { 1. };
        let cadence = crate::settings::schedules::cadence(s, !crate::timeset::hour12());
        let waiting = self.series_parts(s).2 == "bell";
        let mark = self.series_mark(s);
        let h = head.map_or(28., Self::lane_head_height);
        let (face, words) = match head {
            Some(owner) => {
                let (name, life) = self.schedule_lane(owner);
                let second = self.lane_single(mark, &s.schedule.name, &cadence, dim);
                (
                    Some(self.lane_face(owner, life)),
                    self.lane_words(&name, waiting, second),
                )
            }
            None => (
                None,
                self.lane_row_words(mark, &s.schedule.name, &cadence, waiting, dim),
            ),
        };
        let uid = s.schedule.uid.clone();
        let menu = uid.clone();
        let primary = Button::new("lg-edit")
            .focusable(false)
            .accessibility_label(format!("{} {}", i18n::tr("schedules.edit"), s.schedule.name))
            .flex_1()
            .min_w_0()
            .h_full()
            .gap(px(12.))
            .pl(px(if head.is_some() { 12. } else { 64. }))
            // The menu button's place.
            .pr(px(12. + 24. + 8.))
            .line_height(phi())
            .justify_start()
            .overflow_hidden()
            .whitespace_nowrap()
            .children(face)
            .child(words)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.show_series(Some(uid.clone()), cx);
                cx.notify();
            }));
        div()
            .id(SharedString::from(format!("lg:sc:{}", s.schedule.uid)))
            .group("schedule-row")
            .relative()
            .h(px(h))
            .flex_none()
            .flex()
            .items_center()
            .cursor_pointer()
            .when(waiting, |d| d.bg(rgb(t.waiting_bg)))
            .when(lit && !waiting, |d| d.bg(t.row_sel()))
            .when(!lit && !waiting, |d| d.hover(|s| s.bg(t.hover())))
            .child(primary)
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
            .child(
                div()
                    .absolute()
                    .right(px(12.))
                    .top(px((h - 24.) / 2.))
                    .when(!lit, |d| {
                        d.invisible().group_hover("schedule-row", |s| s.visible())
                    })
                    .child(self.series_more(&s.schedule.uid, true, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                    this.schedule_menu(&menu, e.position, true);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    /// A section label: Working, Open, Finished.
    fn ledger_sec(&self, label: &'static str, first: bool) -> AnyElement {
        div()
            .id(SharedString::from(format!("lg-section:{label}")))
            .role(gpui::Role::Heading)
            .aria_label(label)
            .h(px(28.))
            .flex_none()
            .mt(px(if first { 4. } else { 12. }))
            .px(px(16.))
            .flex()
            .items_center()
            .text_size(px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(self.tokens.text_3))
            .child(label)
            .into_any_element()
    }

    pub(super) fn ledger_note(&self, text: &str) -> AnyElement {
        div()
            .id(SharedString::from(format!("lg-note:{text}")))
            .role(gpui::Role::Label)
            .aria_label(text.to_owned())
            .flex_none()
            .py(px(12.))
            .px(px(16.))
            .text_size(px(13.))
            .text_color(rgb(self.tokens.text_dim))
            .child(text.to_owned())
            .into_any_element()
    }

    /// The panel at the right of the panes, or its rail. `None` while no
    /// view can show.
    pub fn ledger_panel(&self, window: &gpui::Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.ledger_shown() {
            return None;
        }
        let t = self.tokens;
        let need = if self.tab_ok(Tab::Tasks) {
            self.ledger_view_of(self.ledger_filter().as_deref()).need
        } else {
            0
        };
        let rail = self.ledger_rail(need, cx);
        if self.ledger_railed() {
            return Some(
                div()
                    .id("ledger")
                    .h_full()
                    .flex_none()
                    .border_l_1()
                    .border_color(rgb(t.rule_strong))
                    .child(rail)
                    .into_any_element(),
            );
        }
        let content = if self.ledger.tab.work() {
            div()
                .id("lg-content")
                .flex()
                .flex_col()
                .child(self.work_head(cx))
                .child(self.work_list(cx))
        } else {
            self.ledger_tasks(window, cx)
        };
        // The keys are in the Ledger: it takes the 2px line along its top edge.
        let pc = self.project_color(
            self.current_project_of_view()
                .and_then(|name| self.projects.iter().find(|p| p.name == name)),
        );
        let content = content
            .h_full()
            .relative()
            .overflow_hidden()
            .bg(rgb(t.item))
            .border_l_1()
            .border_r_1()
            .border_color(rgb(t.rule_strong))
            .when(self.keys == Keys::Ledger, |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w_full()
                        .h(px(2.))
                        .bg(rgb(pc)),
                )
            });
        let width = self.ledger_panel_width() - RAIL;
        if self.ledger_over() {
            // It covers the right of the panes, beside the rail.
            return Some(
                div()
                    .id("ledger")
                    .relative()
                    .h_full()
                    .flex_none()
                    .child(rail)
                    .child(
                        content
                            .absolute()
                            .top_0()
                            .right(px(RAIL))
                            .w(px(width))
                            .occlude()
                            .shadow_lg(),
                    )
                    .into_any_element(),
            );
        }
        Some(
            div()
                .id("ledger")
                .h_full()
                .flex_none()
                .flex()
                .child(content.w(px(width)).flex_none())
                .child(rail)
                .into_any_element(),
        )
    }

    /// Tasks and Schedules: the head and the rows.
    fn ledger_tasks(&self, window: &gpui::Window, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.tokens;
        let view = self.ledger_view_of(self.ledger_filter().as_deref());
        let child = self.split_pair().map(|(_, child)| child);
        // Each row with its key, and where its top is in the list.
        let mut tops: Vec<(String, f32)> = Vec::new();
        let bar = if self.ledger.tab == Tab::Schedules && self.ledger.editor.page().is_some() {
            self.ledger.editor.begin_controls();
            Some(self.schedule_bar(cx))
        } else {
            None
        };
        // Each heading, note, editor and option contributes one accessibility node.
        // Animation wrappers have no role. A schedule error stays inside its option.
        let mut active = None;
        let mut keyed: Vec<(Option<String>, AnyElement)> = Vec::new();
        if self.ledger.tab == Tab::Schedules {
            let st = &self.ledger.editor;
            if let Some(e) = st.read_error.as_ref().or(self.ledger.error.as_ref()) {
                keyed.push((None, self.ledger_note(e)));
            }
            if let Some(page) = st.page() {
                let editor = div()
                    .id("lg-editor")
                    .role(gpui::Role::Group)
                    .aria_label(i18n::tr("ledger.tabSchedules"))
                    .flex_none()
                    .child(self.schedule_body(window, cx));
                keyed.push((None, editor.into_any_element()));
                if page.is_some() {
                    keyed.push((None, self.ledger_sec(i18n::tr("schedules.runs"), false)));
                    let lines = self.series_lines();
                    if lines.is_empty() {
                        keyed.push((None, self.ledger_note(i18n::tr("schedules.noRuns"))));
                    }
                    for l in lines {
                        if self.lit_ledger_row() == Some(l.uid.as_str()) {
                            active = Some(keyed.len());
                        }
                        keyed.push((None, self.ledger_line(&l, child.as_deref(), false, false, cx)));
                    }
                }
            } else {
                let lines = self.schedule_lines();
                if lines.is_empty() && st.read_error.is_none() {
                    keyed.push((None, self.ledger_note(i18n::tr("schedules.none"))));
                }
                let mut y = 0.;
                for line in lines {
                    let (s, head) = match line {
                        Sched::Head(owner, count) => {
                            y += Self::lane_head_height(owner);
                            keyed.push((None, self.schedule_head(owner, count)));
                            continue;
                        }
                        Sched::Single(owner, s) => (s, Some(owner)),
                        Sched::Row(s) => (s, None),
                    };
                    let key = format!("sc:{}", s.schedule.uid);
                    tops.push((key.clone(), y));
                    y += head.map_or(28., Self::lane_head_height);
                    let lit = self.lit_ledger_row() == Some(key.as_str());
                    if lit {
                        active = Some(keyed.len());
                    }
                    let mut row = div()
                        .id(SharedString::from(format!("lg-option:{key}")))
                        .role(gpui::Role::ListBoxOption)
                        .aria_label(s.schedule.name.clone())
                        .aria_selected(lit)
                        .when(lit, |d| d.aria_active_descendant())
                        .flex_none()
                        .flex()
                        .flex_col()
                        .child(self.schedule_line(s, head, lit, cx));
                    if let Some(e) = st.failure(&s.schedule.uid) {
                        row = row.child(
                            div()
                                .pl(px(64.))
                                .pr(px(16.))
                                .pt(px(2.))
                                .pb(px(8.))
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .text_color(rgb(t.error_text))
                                .child(e.to_owned()),
                        );
                    }
                    keyed.push((Some(key), row.into_any_element()));
                }
            }
        } else {
            let watched_uids: HashSet<String> = self
                .ledger_owner()
                .filter(|owner| self.owner_watching(owner))
                .map(|owner| {
                    self.watched_tasks(&owner)
                        .into_iter()
                        .map(|w| w.uid)
                        .collect()
                })
                .unwrap_or_default();
            let mut y = 0.;
            for (i, item) in view.items.iter().enumerate() {
                match item {
                    Item::Sec(label) => {
                        y += if i == 0 { 32. } else { 40. };
                        keyed.push((None, self.ledger_sec(label, i == 0)));
                    }
                    Item::Note(text) => {
                        y += 43.;
                        keyed.push((None, self.ledger_note(text)));
                    }
                    Item::Line(l) => {
                        if self.lit_ledger_row() == Some(l.uid.as_str()) {
                            active = Some(keyed.len());
                        }
                        tops.push((l.uid.clone(), y));
                        y += 28.;
                        let watched = watched_uids.contains(&l.uid);
                        let line = self.ledger_line(l, child.as_deref(), watched, false, cx);
                        keyed.push((Some(l.uid.clone()), line));
                    }
                }
            }
        }
        // After the fields in the tab order, and outside their scroll.
        let footer = (self.ledger.tab == Tab::Schedules)
            .then(|| self.ledger_schedule_footer(cx))
            .flatten();
        let list_label = self.ledger.tab.word();
        // Rows slide to their new place. A new row fades in, and a row that
        // left fades out where it stood.
        let mut motion = self.ledger.motion.borrow_mut();
        motion.step(tops, view.clone(), self.ledger.loaded);
        let moving = motion.live();
        let seq = motion.seq;
        let mut rows: Vec<AnyElement> = keyed
            .into_iter()
            .map(|(key, el)| {
                let Some(key) = key.filter(|_| moving) else {
                    return el;
                };
                if let Some(&dy) = motion.moved.get(&key) {
                    div()
                        .relative()
                        .flex_none()
                        .child(el)
                        .with_animation(
                            SharedString::from(format!("lg-move:{key}:{seq}")),
                            Animation::new(MOVE).with_easing(ease),
                            move |d, delta| d.top(px(dy * (1. - delta))),
                        )
                        .into_any_element()
                } else if motion.fresh.contains(&key) {
                    div()
                        .flex_none()
                        .child(el)
                        .with_animation(
                            SharedString::from(format!("lg-in:{key}:{seq}")),
                            Animation::new(FADE).with_easing(ease),
                            |d, delta| d.opacity(delta),
                        )
                        .into_any_element()
                } else {
                    el
                }
            })
            .collect();
        if moving && let Some(old) = &motion.ghost_view {
            for (key, top) in &motion.ghosts {
                let line = old.items.iter().find_map(|i| match i {
                    Item::Line(l) if l.uid == *key => Some(l),
                    _ => None,
                });
                let Some(line) = line else { continue };
                rows.push(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(*top))
                        .w_full()
                        .child(self.ledger_line(line, None, false, true, cx))
                        .with_animation(
                            SharedString::from(format!("lg-out:{key}:{seq}")),
                            Animation::new(FADE).with_easing(ease),
                            |d, delta| d.opacity(1. - delta),
                        )
                        .into_any_element(),
                );
            }
        }
        drop(motion);
        div()
                .id("lg-content")
                .flex()
                .flex_col()
                .child(self.ledger_head(&view, cx))
                .children(bar)
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .child(
                            div()
                                .id("lg-list")
                                .role(gpui::Role::ListBox)
                                .aria_label(list_label)
                                .when_some(active, |d, index| {
                                    d.a11y_synthetic_children(move |builder| {
                                        let list = builder.parent_node();
                                        if let Some(&row) = list.children().get(index) {
                                            list.set_active_descendant(row);
                                        }
                                    })
                                })
                                .size_full()
                                .relative()
                                .flex()
                                .flex_col()
                                .overflow_y_scroll()
                                .track_scroll(&self.ledger.scroll)
                                .pb(px(10.))
                                .children(rows),
                        )
                        .child(self.overlay_scrollbar(&self.ledger.scroll)),
                )
                .children(footer)
    }

    /// What the Skipper split adds to the head of the Skipper's pane: the
    /// split button with its child count. With no children it is dim and
    /// does nothing. `paneHeader.ts` of the desktop app.
    pub fn split_button(&self, id: &str, cx: &Context<Self>) -> Option<AnyElement> {
        if !self.ledger_is_split_skipper(id) || self.peek_on() {
            return None;
        }
        let t = self.tokens;
        let n = self.ledger_children().len();
        let on = self.ledger_split_child().is_some();
        let key = crate::keys::label_of("child-next");
        let tip = if on {
            i18n::tr("pane.closeSplit").to_owned()
        } else if key.is_empty() {
            i18n::tr("pane.openSplit").to_owned()
        } else {
            format!("{} ({key})", i18n::tr("pane.openSplit"))
        };
        let ink = if n == 0 {
            t.text_dim
        } else if on {
            t.text
        } else {
            t.text_3
        };
        let button = Button::new(SharedString::from(format!("head-split:{id}")))
            .focusable(false)
            .accessibility_label(i18n::tr("gpui.splitChildren"))
            .line_height(phi())
            .group("head-split")
            .h_full()
            .flex_none()
            .px(px(6.))
            .flex()
            .items_center()
            .when(n > 0, |d| d.cursor_pointer())
            .child(
                div()
                    .h(px(28.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(6.))
                    .text_size(px(12.))
                    .text_color(rgb(ink))
                    .when(on, |d| d.bg(t.btn_fill()))
                    .when(n > 0, |d| {
                        d.group_hover("head-split", |s| s.bg(t.hover()).text_color(rgb(t.text)))
                    })
                    .child(
                        svg()
                            .path(icons::path("layouts-columns"))
                            .size(px(12.))
                            .flex_none()
                            .text_color(rgb(ink)),
                    )
                    .child(n.to_string()),
            )
            // A press on the button does not select text in the pane.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_split();
                cx.notify();
            }));
        Some(self.tip(button, tip).into_any_element())
    }

    /// The chevron beside the child's title: it opens the list of children.
    pub fn child_picker(&self, id: &str, cx: &Context<Self>) -> Option<AnyElement> {
        if self.ledger_split_child().as_deref() != Some(id) {
            return None;
        }
        let t = self.tokens;
        let button = Button::new(SharedString::from(format!("head-pick:{id}")))
            .focusable(false)
            .accessibility_label(i18n::tr("pane.children"))
            .h_full()
            .flex_none()
            .ml(px(-6.))
            .flex()
            .items_center()
            .cursor_pointer()
            .group("head-pick")
            .w(px(22.))
            .justify_center()
            .when(self.ledger.children.is_some(), |d| d.h(px(22.)).rounded(px(4.)).bg(t.btn_fill()))
            .child(
                svg()
                    .path(icons::path("chevron"))
                    .size(px(14.))
                    .text_color(rgb(t.text_3))
                    .group_hover("head-pick", |s| s.text_color(rgb(t.text))),
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.toggle_child_list();
                window.focus(&this.focus, cx);
                cx.notify();
            }));
        Some(self.tip(button, i18n::tr("pane.children")).into_any_element())
    }

    /// The project of the Skipper whose view is on screen, for the panel's line.
    fn current_project_of_view(&self) -> Option<String> {
        let sk = self.ledger.view.as_deref()?;
        let s = &self.screens[self.find(sk)?].info;
        self.session_place(s)
            .map(|pl| self.projects[pl.project].name.clone())
    }
}
