//! The child grid shares the split's width but never enters its saved layout.
use crate::{Keys, Workspace, i18n, icons};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, base::Button, div,
    prelude::FluentBuilder, px, rgb, svg,
};
use skiff_core::session::SessionState;

#[derive(Default)]
pub(super) struct Dock {
    query: String,
    lit: Option<String>,
    shown: Option<String>,
    scroll: ScrollHandle,
    cols: usize,
    // Reveal on navigation or reflow, never on a redraw after a wheel event.
    revealed: Option<(usize, f32, f32)>,
}

impl Workspace {
    pub(super) fn toggle_child_dock(&mut self) {
        if self.ledger.dock.is_some() {
            self.close_child_dock();
        } else if self.ledger_split_child().is_some() {
            self.ledger.dock = Some(Dock::default());
            self.keys = Keys::Children;
        }
    }

    pub(super) fn close_child_dock(&mut self) {
        self.ledger.dock = None;
        if self.keys == Keys::Children {
            self.keys = Keys::Terminal;
        }
    }

    fn child_matches(&self, query: &str) -> Vec<usize> {
        let query = query.to_lowercase();
        self.ledger_children()
            .into_iter()
            .filter_map(|id| self.find(&id))
            .filter(|&i| query.is_empty() || self.screens[i].name().to_lowercase().contains(&query))
            .collect()
    }

    pub(crate) fn child_filter(&mut self, text: &str) {
        if let Some(dock) = &mut self.ledger.dock {
            dock.query.extend(text.chars().filter(|c| !c.is_control()));
            dock.lit = None;
            dock.revealed = None;
        }
    }

    fn pick_child(&mut self, id: &str) {
        // A session can leave this split between a press and its click.
        if self.ledger.dock.is_some()
            && self.ledger_split_child().is_some()
            && self.ledger_children().iter().any(|c| c == id)
        {
            self.show_child(id, true);
            if let Some(dock) = &mut self.ledger.dock {
                dock.query.clear();
                dock.lit = Some(id.to_owned());
                dock.revealed = None;
            }
        }
    }

    pub(crate) fn child_dock_key(&mut self, key: &str) {
        let Some(query) = self.ledger.dock.as_ref().map(|d| &d.query) else {
            return;
        };
        let matches = self.child_matches(query);
        let Some(dock) = &mut self.ledger.dock else {
            return;
        };
        match key {
            "escape" if dock.query.is_empty() => self.close_child_dock(),
            "escape" | "backspace" => {
                if key == "escape" {
                    dock.query.clear();
                } else {
                    dock.query.pop();
                }
                dock.lit = if dock.query.is_empty() {
                    dock.shown.clone()
                } else {
                    None
                };
                dock.revealed = None;
            }
            _ if matches.is_empty() => {}
            _ => {
                let at = matches
                    .iter()
                    .position(|&i| Some(&self.screens[i].info.id) == dock.lit.as_ref())
                    .unwrap_or(0);
                let cols = dock.cols.max(1);
                let next = match key {
                    "enter" => {
                        let id = self.screens[matches[at]].info.id.clone();
                        return self.pick_child(&id);
                    }
                    "up" => at.checked_sub(cols).unwrap_or(at),
                    "down" if at / cols < (matches.len() - 1) / cols => {
                        (at + cols).min(matches.len() - 1)
                    }
                    "left" => at.saturating_sub(1),
                    "right" => (at + 1).min(matches.len() - 1),
                    _ => return,
                };
                dock.lit = Some(self.screens[matches[next]].info.id.clone());
                dock.revealed = None;
            }
        }
    }

    pub(crate) fn child_dock(
        &mut self,
        w: f32,
        h: f32,
        cx: &Context<Self>,
    ) -> (f32, Option<AnyElement>) {
        let shown = self.ledger_split_child();
        let Some(mut dock) = self.ledger.dock.take() else {
            return (0., None);
        };
        let z = self.font_px / crate::screen::FONT_SIZE;
        let (cols, width) = if w >= 1120. * z {
            (2, 530. * z)
        } else {
            // Leave most of a small split to its two terminals.
            (1, (265. * z).min(w * 0.4))
        };
        let focused = self.keys == Keys::Children;
        if dock.shown != shown || !focused {
            dock.query.clear();
            dock.lit = shown.clone();
            dock.shown = shown.clone();
        }
        let matches = self.child_matches(&dock.query);
        let at = matches
            .iter()
            .position(|&i| Some(&self.screens[i].info.id) == dock.lit.as_ref())
            .unwrap_or(0);
        dock.lit = matches.get(at).map(|&i| self.screens[i].info.id.clone());
        let reveal = (at / cols, h, z);
        if dock.cols != cols || dock.revealed != Some(reveal) {
            dock.cols = cols;
            dock.revealed = Some(reveal);
            dock.scroll.scroll_to_item(at / cols);
        }
        let grid = self.child_grid(&dock, &matches, width, z, cx);
        self.ledger.dock = Some(dock);
        (width, Some(grid))
    }

    fn child_grid(
        &self,
        dock: &Dock,
        matches: &[usize],
        width: f32,
        z: f32,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let u = |n| px(n * z);
        let cols = dock.cols;
        let mut caption = dock.query.clone();
        if caption.is_empty()
            && let Some(id) = &dock.shown
            && let Some(i) = self.find(id)
            && !matches.contains(&i)
        {
            caption = i18n::arg("pane.splitShown", "name", &self.screens[i].name());
        }
        let close = self
            .icon_btn(
                "children-close",
                "x",
                i18n::tr("dialog.close"),
                14. * z,
                (28. * z, 28. * z),
            )
            .size(u(32.))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_child_dock();
                cx.notify();
            }));
        let head = div()
            .h(u(40.))
            .flex_none()
            .flex()
            .items_center()
            .pl(u(14.))
            .pr(u(4.))
            .gap(u(8.))
            .bg(rgb(t.head))
            .border_b_1()
            .border_color(rgb(t.rule))
            .text_size(u(12.))
            .text_color(rgb(t.text_3))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(i18n::tr("pane.children")),
            )
            .child(
                div()
                    .text_color(rgb(t.text_dim))
                    .child(matches.len().to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(t.text))
                    .child(caption),
            )
            .child(self.tip(close, i18n::tr("dialog.close")));
        let rows = matches.chunks(cols).map(|row| {
            div()
                .flex()
                .h(u(50.))
                .flex_none()
                .border_b_1()
                .border_color(rgb(t.rule))
                .children(
                    row.iter()
                        .enumerate()
                        .map(|(col, &i)| self.child_card(dock, i, col, z, cx)),
                )
        });
        let grid = div()
            .id("children-grid")
            .size_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&dock.scroll)
            .children(rows);
        let panel = div()
            .w(px(width))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(t.head))
            .border_r_1()
            .border_color(rgb(t.rule_strong))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.keys = Keys::Children;
                    window.focus(&this.focus, cx);
                    cx.notify();
                }),
            )
            .child(head)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(grid)
                    .child(self.overlay_scrollbar(&dock.scroll)),
            );
        panel.into_any_element()
    }

    fn child_card(
        &self,
        dock: &Dock,
        index: usize,
        col: usize,
        z: f32,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let u = |n| px(n * z);
        let s = &self.screens[index];
        let id = s.info.id.as_str();
        let selected = dock.shown.as_deref() == Some(id);
        let lit = if self.keys == Keys::Children {
            dock.lit.as_deref() == Some(id)
        } else {
            selected
        };
        let kind = icons::agent_kind(&s.info);
        let waiting = s.info.state == SessionState::Waiting;
        let name = s.name();
        let task = self.pane_task(id);
        let own = id.to_owned();
        let label = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(u(20.))
                    .flex()
                    .items_center()
                    .gap(u(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(u(13.))
                            .font_weight(if selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(rgb(if waiting { t.waiting_text } else { t.text }))
                            .child(name.clone()),
                    )
                    .children(self.state_mark(&s.info)),
            )
            .when(!task.is_empty(), |d| {
                d.child(
                    div()
                        .truncate()
                        .line_height(u(19.))
                        .text_size(u(12.))
                        .text_color(rgb(if waiting { t.waiting_text } else { t.text_3 }))
                        .child(task),
                )
            });
        Button::new(SharedString::from(format!("child:{id}")))
            .focusable(false)
            .accessibility_label(name)
            .relative()
            .w(gpui::relative(1. / dock.cols as f32))
            .flex_none()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .flex()
            .items_start()
            .pl(u(14.))
            .pr(u(12.))
            .pt(u(5.))
            .gap(u(9.))
            .cursor_pointer()
            .when(col + 1 < dock.cols, |d| {
                d.border_r_1().border_color(rgb(t.rule))
            })
            .bg(rgb(if waiting { t.waiting_bg } else { t.item }))
            .when(lit && !waiting, |d| d.bg(t.row_sel()))
            .when(!lit && !waiting, |d| d.hover(|s| s.bg(t.hover())))
            .child(
                svg()
                    .path(icons::path(kind))
                    .mt(u(3.))
                    .size(u(14.))
                    .flex_none()
                    .text_color(rgb(t.ink(icons::agent_color(kind)))),
            )
            .child(label)
            .when(selected || lit, |d| {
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
            .on_click(cx.listener(move |this, _, window, cx| {
                this.pick_child(&own);
                window.focus(&this.focus, cx);
                cx.notify();
            }))
            .into_any_element()
    }
}
