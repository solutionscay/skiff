//! The Ledger panel as `styles/ledger.css` draws it: a 40px head with the
//! Tasks | Schedules tabs, the count of the tasks that need the person and
//! the fold chevron, then one 28px line for each row. Folded, it is a 28px
//! rail with the chevron and the amber count.
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Transformation,
    base::{Tab as KitTab, Tabs},
    div, phi,
    prelude::FluentBuilder,
    px, rgb, svg,
};

use super::{Item, Line, Mark, Projection, RAIL, Stop, Tab, WIDTH, model::St, model::Target};
use crate::{Keys, Workspace, icons, theme, tree::rgba_of};

/// A quarter turn, for the chevron.
const TURN: f32 = std::f32::consts::FRAC_PI_2;

impl Workspace {
    /// The control has the keys: Tab went to it.
    fn stop_on(&self, stop: Stop) -> bool {
        self.keys == Keys::Ledger && self.ledger.stop == Some(stop)
    }

    /// The fold chevron: it points right in the open panel and left on the rail.
    fn fold_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.tokens;
        let folded = self.ledger.folded;
        let what = if folded {
            "Show the Ledger"
        } else {
            "Hide the Ledger"
        };
        let key = crate::keys::label_of("ledger");
        let tip = if key.is_empty() {
            what.to_owned()
        } else {
            format!("{what} ({key})")
        };
        let button = div()
            .id("lg-fold")
            .w(px(RAIL))
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_color(rgb(t.text_3))
            .hover(|s| s.bg(t.hover()).text_color(rgb(t.text)))
            .when(self.stop_on(Stop::Fold), |d| {
                d.border_1().border_color(rgb(t.text_3))
            })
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

    /// The folded panel: a chevron that opens it, and the amber count under it.
    fn ledger_rail(&self, need: usize, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let words = if need == 1 {
            "1 ledger task needs you".to_owned()
        } else {
            format!("{need} ledger tasks need you")
        };
        let count = div()
            .id("lg-rail-need")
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
        div()
            .id("ledger")
            .w(px(RAIL))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .bg(rgb(t.item))
            .border_l_1()
            .border_color(rgb(t.rule_strong))
            .child(
                div()
                    .w_full()
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .child(self.fold_button(cx)),
            )
            .when(need > 0, |d| d.child(self.tip(count, words)))
            .into_any_element()
    }

    /// One tab of the head: its icon, its word and its count.
    fn ledger_tab_el(&self, tab: Tab, count: usize, cx: &Context<Self>) -> KitTab {
        let t = self.tokens;
        let (id, icon, word, stop) = match tab {
            Tab::Tasks => ("lg-tab-tasks", "indicators-check", "Tasks", Stop::Tasks),
            Tab::Schedules => (
                "lg-tab-schedules",
                "schedule-refresh-cw",
                "Schedules",
                Stop::Schedules,
            ),
        };
        let on = self.ledger.tab == tab;
        let fill = rgba_of(t.text, if on { 0.14 } else { 0.06 });
        KitTab::new(id)
            .selected(on)
            .group(id)
            .h_full()
            .flex_none()
            .px(px(2.))
            .line_height(phi())
            .cursor_pointer()
            .child(
                div()
                    .h(px(28.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(6.))
                    .text_size(px(13.))
                    .text_color(rgb(if on { t.text } else { t.text_3 }))
                    .when(on, |d| d.bg(fill).font_weight(FontWeight::SEMIBOLD))
                    .when(!on, |d| {
                        d.group_hover(id, |s| s.bg(fill).text_color(rgb(t.text)))
                    })
                    .when(self.stop_on(stop), |d| {
                        d.border_1().border_color(rgb(t.text_3))
                    })
                    .child(
                        svg()
                            .path(icons::path(icon))
                            .size(px(14.))
                            .flex_none()
                            .text_color(rgb(if on { t.text } else { t.text_3 })),
                    )
                    .child(word)
                    .child(
                        div()
                            .font_family("JetBrains Mono")
                            .font_weight(FontWeight::NORMAL)
                            .text_size(px(11.))
                            .text_color(rgb(t.text_dim))
                            .child(count.to_string()),
                    ),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.ledger_press(stop, window, cx);
                cx.notify();
            }))
    }

    /// The head: the tabs, the scope button, the count that needs the
    /// person, "+" on Schedules, and the fold chevron.
    fn ledger_head(&self, view: &Projection, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let schedules = self.ledger.tab == Tab::Schedules;
        let need = view.need;
        let tabs = Tabs::new("lg-tabs")
            .tab_stop(false)
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .ml(px(-6.))
            .child(self.ledger_tab_el(Tab::Tasks, view.units, cx))
            .child(self.ledger_tab_el(Tab::Schedules, self.shown_schedules().len(), cx));
        let mut head = div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(16.))
            .text_size(px(13.))
            .child(tabs);
        // The workspace's work, or All work. A click switches.
        if let Some(d) = &self.workspace {
            let name = crate::workspace::name_of(&d.path);
            let all = self.ledger.all_work;
            let tip = if all {
                format!("Every row shows. Show only {name} work.")
            } else {
                format!("Only {name} work shows. Show all work.")
            };
            let button = div()
                .id("lg-scope")
                .h(px(24.))
                .px(px(8.))
                .flex_none()
                .max_w(px(96.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .cursor_pointer()
                .text_size(px(12.))
                .text_color(rgb(t.text_2))
                .bg(t.btn_fill())
                .hover(|s| s.bg(rgba_of(t.text, 0.14)))
                .when(self.stop_on(Stop::Scope), |d| {
                    d.border_1().border_color(rgb(t.text_3))
                })
                .child(
                    div()
                        .truncate()
                        .child(if all { "All work".to_owned() } else { name }),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.ledger_press(Stop::Scope, window, cx);
                    cx.notify();
                }));
            head = head.child(self.tip(button, tip));
        }
        if need > 0 {
            let words = if need == 1 {
                "1 needs you".to_owned()
            } else {
                format!("{need} need you")
            };
            // Beside "+" the count stands alone, with its dot.
            let button = div()
                .id("lg-need")
                .h(px(28.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(5.))
                .cursor_pointer()
                .text_size(px(13.))
                .text_color(rgb(t.waiting_text))
                .hover(|s| s.underline())
                .when(self.stop_on(Stop::Need), |d| {
                    d.border_1().border_color(rgb(t.text_3))
                })
                .when(schedules, |d| {
                    d.child(div().size(px(6.)).rounded_full().bg(rgb(t.waiting)))
                        .child(need.to_string())
                })
                .when(!schedules, |d| d.child(words.clone()))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.ledger_press(Stop::Need, window, cx);
                    cx.notify();
                }));
            let tip = if schedules {
                words
            } else {
                "Go to the first row that needs you".to_owned()
            };
            head = head.child(self.tip(button, tip));
        }
        if schedules && !self.live() {
            let add = self
                .icon_btn("lg-add", "plus", "New schedule…", 12., (24., 24.))
                .w(px(24.))
                .h(px(28.))
                .when(self.stop_on(Stop::Add), |d| {
                    d.border_1().border_color(rgb(t.text_3))
                });
            head = head.child(self.tip(add, "New schedule…").on_click(cx.listener(
                |this, _, window, cx| {
                    this.ledger_press(Stop::Add, window, cx);
                    cx.notify();
                },
            )));
        }
        head.child(self.fold_button(cx)).into_any_element()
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

    /// One 28px line: the mark, the title, the pane name, the count, the icon.
    fn ledger_line(&self, l: &Line, child: Option<&str>, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let keys = self.keys == Keys::Ledger && self.ledger.stop.is_none();
        let lit = keys && self.ledger.lit.as_deref() == Some(l.uid.as_str());
        // The child pane on screen: the 2px bar, no tint.
        let shown = l.pane.as_deref().is_some_and(|p| Some(p) == child);
        let click = l
            .click
            .clone()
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
            .id(SharedString::from(format!("lg:{}", l.uid)))
            .h(px(28.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(indent))
            .pr(px(16.))
            .text_size(px(13.));
        let bar = |d: Stateful<Div>, color: u32| {
            d.border_l_2().border_color(rgb(color)).pl(px(indent - 2.))
        };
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
        row = row.child(self.ledger_mark(l)).child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(rgb(title_color))
                .when(l.head, |d| d.font_weight(FontWeight::SEMIBOLD))
                .child(l.title.clone()),
        );
        if !l.label.is_empty() {
            // The pane name gives way first. A word that says what the row needs stays whole.
            row = row.child(
                div()
                    .when(l.need, |d| d.flex_none())
                    .when(!l.need, |d| d.min_w(px(28.)).max_w(px(140.)))
                    .truncate()
                    .text_size(px(11.))
                    .text_color(rgb(if l.need { t.waiting_text } else { t.text_dim }))
                    .child(l.label.clone()),
            );
        }
        if let Some(count) = &l.count {
            row = row.child(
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
        match &l.icon {
            Some(icon) => {
                let (glyph, tip) = match icon {
                    Target::Result(_) => ("documents-file", "Open result"),
                    _ => ("shell", "Open pane"),
                };
                let target = icon.clone();
                let button = self
                    .icon_btn(
                        SharedString::from(format!("lg-ico:{}", l.uid)),
                        glyph,
                        tip,
                        12.,
                        (24., 24.),
                    )
                    .w(px(24.))
                    .h(px(28.))
                    .ml(px(-4.));
                row = row.child(self.tip(button, tip).on_click(cx.listener(
                    move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.ledger_open(target.clone(), cx);
                        cx.notify();
                    },
                )));
            }
            None if l.count.is_none() => row = row.child(div().w(px(20.)).flex_none()),
            None => {}
        }
        match click {
            Some(target) => row
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.ledger_open(target.clone(), cx);
                    window.focus(&this.focus, cx);
                    cx.notify();
                }))
                .into_any_element(),
            None => row.into_any_element(),
        }
    }

    /// A schedule in the Schedules tab: 80px, the face of the Skipper that
    /// gets the task, then the name, when it runs and its state.
    fn schedule_line(&self, s: &skiff_client::schedule::Summary, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let key = format!("sc:{}", s.schedule.uid);
        let lit = self.keys == Keys::Ledger
            && self.ledger.stop.is_none()
            && self.ledger.lit.as_deref() == Some(key.as_str());
        let paused = s.schedule.paused_at.is_some();
        // A Skipper gets the task: its face. Else the project's letters, or a prompt sign.
        let owner = s
            .schedule
            .owner
            .as_deref()
            .filter(|_| s.schedule.target.as_deref() == Some("skipper"));
        let face = match owner {
            Some(super::GRAND) => self.face(None, 48.),
            Some(scope) => self.face(Some(scope), 48.),
            None => {
                let p = s
                    .schedule
                    .project
                    .as_deref()
                    .and_then(|n| self.projects.iter().find(|p| p.name == n));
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
        };
        let (state, color) = if paused {
            ("Paused".to_owned(), t.text_dim)
        } else if s.open {
            ("Running".to_owned(), t.working)
        } else {
            match (&s.next, s.last) {
                (Some(next), Some("failed")) => (format!("Failed · next {next}"), t.error_text),
                (Some(next), _) => (format!("Next {next}"), t.text_3),
                (None, Some(last)) => (last.to_owned(), t.text_3),
                (None, None) => (String::new(), t.text_3),
            }
        };
        let dim = |c: u32| if paused { t.text_dim } else { c };
        let mut row = div()
            .id(SharedString::from(format!("lg:{key}")))
            .h(px(80.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(12.))
            .pl(px(10.))
            .pr(px(16.))
            .cursor_pointer();
        row = if lit {
            row.bg(t.row_sel())
                .border_l_2()
                .border_color(rgb(t.sel_bar))
                .pl(px(8.))
        } else {
            row.hover(|s| s.bg(t.hover()))
        };
        row.child(
            div()
                .flex_none()
                .when(paused, |d| d.opacity(0.45))
                .child(face),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(1.))
                .child(
                    div()
                        .truncate()
                        .text_size(px(16.))
                        .line_height(px(21.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(dim(t.text)))
                        .child(s.schedule.name.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .text_color(rgb(dim(if lit { t.text_2 } else { t.text_3 })))
                        .child(s.when.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(color))
                        .child(state),
                ),
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.run(
                crate::ui::Act::SettingsTab(crate::settings::Tab::Schedules),
                window,
                cx,
            );
            cx.notify();
        }))
        .into_any_element()
    }

    /// A section label: Working, Open, Finished.
    fn ledger_sec(&self, label: &'static str, first: bool) -> AnyElement {
        div()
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

    fn ledger_note(&self, text: &str) -> AnyElement {
        div()
            .flex_none()
            .py(px(12.))
            .px(px(16.))
            .text_size(px(13.))
            .text_color(rgb(self.tokens.text_dim))
            .child(text.to_owned())
            .into_any_element()
    }

    /// The panel at the right of the Skipper's pane, or its rail. `None`
    /// while no Skipper's view is on screen.
    pub fn ledger_panel(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if !self.ledger_shown() {
            return None;
        }
        let t = self.tokens;
        let view = self.ledger_view_of(self.ledger_filter().as_deref());
        if self.ledger.folded {
            return Some(self.ledger_rail(view.need, cx));
        }
        let child = self.split_pair().map(|(_, child)| child);
        let rows: Vec<AnyElement> = if self.ledger.tab == Tab::Schedules {
            let mut rows: Vec<AnyElement> = self
                .shown_schedules()
                .into_iter()
                .map(|s| self.schedule_line(s, cx))
                .collect();
            if let Some(e) = &self.ledger.schedule_error {
                rows.push(self.ledger_note(e));
            }
            rows
        } else {
            view.items
                .iter()
                .enumerate()
                .map(|(i, item)| match item {
                    Item::Sec(label) => self.ledger_sec(label, i == 0),
                    Item::Note(text) => self.ledger_note(text),
                    Item::Line(l) => self.ledger_line(l, child.as_deref(), cx),
                })
                .collect()
        };
        // The keys are in the Ledger: it takes the 2px line along its top edge.
        let pc = self.project_color(
            self.current_project_of_view()
                .and_then(|name| self.projects.iter().find(|p| p.name == name)),
        );
        Some(
            div()
                .id("ledger")
                .w(px(WIDTH))
                .h_full()
                .flex_none()
                .flex()
                .flex_col()
                .relative()
                .overflow_hidden()
                .bg(rgb(t.item))
                .border_l_1()
                .border_color(rgb(t.rule_strong))
                .child(self.ledger_head(&view, cx))
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .child(
                            div()
                                .id("lg-list")
                                .size_full()
                                .flex()
                                .flex_col()
                                .overflow_y_scroll()
                                .track_scroll(&self.ledger.scroll)
                                .pb(px(10.))
                                .children(rows),
                        )
                        .child(self.thin_scrollbar(&self.ledger.scroll)),
                )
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
                })
                .into_any_element(),
        )
    }

    /// The project of the Skipper whose view is on screen, for the panel's line.
    fn current_project_of_view(&self) -> Option<String> {
        let sk = self.ledger.view.as_deref()?;
        let s = &self.screens[self.find(sk)?].info;
        self.session_place(s)
            .map(|pl| self.projects[pl.project].name.clone())
    }
}
