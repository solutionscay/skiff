//! The Children list of a Skipper split: an overlay over the child's
//! terminal, under the child's header. It never takes room in the split.
use crate::{Keys, Workspace, i18n, icons};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, base::Button, div,
    prelude::FluentBuilder, px, rgb, svg,
};
use skiff_core::session::SessionState;

/// A section head and a child row.
const HEAD_H: f32 = 28.;
const ROW_H: f32 = 26.;

#[derive(Default)]
pub(super) struct List {
    /// The row with the highlight.
    lit: Option<String>,
    shown: Option<String>,
    scroll: ScrollHandle,
    // Reveal on navigation, never on a redraw after a wheel event.
    revealed: Option<String>,
}

/// The sections, in order: Needs you, Working, Idle.
fn section(state: SessionState) -> usize {
    match state {
        SessionState::Waiting => 0,
        SessionState::Working => 1,
        _ => 2,
    }
}

impl Workspace {
    pub(super) fn toggle_child_list(&mut self) {
        if self.ledger.children.is_some() {
            self.close_child_list();
        } else if self.ledger_split_child().is_some() {
            self.ledger.children = Some(List::default());
            self.keys = Keys::Children;
        }
    }

    /// Closes the list. The keys go back to the terminal.
    pub(super) fn close_child_list(&mut self) {
        self.ledger.children = None;
        if self.keys == Keys::Children {
            self.keys = Keys::Terminal;
        }
    }

    /// The children by section, each section in the order of the children.
    fn child_sections(&self) -> [Vec<usize>; 3] {
        let mut out: [Vec<usize>; 3] = Default::default();
        for i in self
            .ledger_children()
            .into_iter()
            .filter_map(|id| self.find(&id))
        {
            out[section(self.screens[i].info.state)].push(i);
        }
        out
    }

    fn pick_child(&mut self, id: &str) {
        // A session can leave this split between a press and its click.
        if self.ledger.children.is_some()
            && self.ledger_split_child().is_some()
            && self.ledger_children().iter().any(|c| c == id)
        {
            self.show_child(id, true);
        }
        self.close_child_list();
    }

    pub(crate) fn child_list_key(&mut self, key: &str) {
        let rows: Vec<String> = self
            .child_sections()
            .iter()
            .flatten()
            .map(|&i| self.screens[i].info.id.clone())
            .collect();
        let Some(list) = &mut self.ledger.children else {
            return;
        };
        if key == "escape" {
            return self.close_child_list();
        }
        if rows.is_empty() {
            return;
        }
        let at = rows
            .iter()
            .position(|id| Some(id) == list.lit.as_ref())
            .unwrap_or(0);
        let last = rows.len() - 1;
        let next = match key {
            "enter" => {
                let id = rows[at].clone();
                return self.pick_child(&id);
            }
            "up" => at.saturating_sub(1),
            "down" => (at + 1).min(last),
            "home" => 0,
            "end" => last,
            _ => return,
        };
        list.lit = Some(rows[next].clone());
    }

    /// Each frame, before the panes draw: the highlight starts on the shown
    /// child, and the list scrolls the least distance that shows the highlight.
    pub(crate) fn settle_child_list(&mut self) {
        if self.ledger.children.is_none() {
            return;
        }
        let shown = self.ledger_split_child();
        if shown.is_none() || self.maximized.is_some() {
            return self.close_child_list();
        }
        // The keys went to another place: a press outside the list closes it.
        if self.keys != Keys::Children {
            return self.close_child_list();
        }
        let sections = self.child_sections();
        let Some(list) = &mut self.ledger.children else {
            return;
        };
        if list.shown != shown {
            list.lit = shown.clone();
            list.shown = shown;
        }
        // A section with no child has no head.
        let mut line = 0;
        let mut found = None;
        for rows in sections.iter().filter(|rows| !rows.is_empty()) {
            line += 1;
            for &i in rows {
                if Some(&self.screens[i].info.id) == list.lit.as_ref() {
                    found = Some(line);
                }
                line += 1;
            }
        }
        if list.revealed != list.lit {
            list.revealed = list.lit.clone();
            if let Some(line) = found {
                list.scroll.scroll_to_item(line);
            }
        }
    }

    /// The list over the terminal of the split's child `id`. It fills the
    /// room under the header: a press outside the rows closes it.
    pub(crate) fn child_overlay(&self, id: &str, cx: &Context<Self>) -> Option<AnyElement> {
        let list = self.ledger.children.as_ref()?;
        if self.ledger_split_child().as_deref() != Some(id) {
            return None;
        }
        let t = self.tokens;
        let titles = [
            i18n::tr("skippers.wordNeeds"),
            i18n::tr("skippers.wordWorking"),
            i18n::tr("skippers.wordIdle"),
        ];
        let mut lines: Vec<AnyElement> = Vec::new();
        for (rows, title) in self.child_sections().iter().zip(titles) {
            if rows.is_empty() {
                continue;
            }
            lines.push(
                div()
                    .h(px(HEAD_H))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .pl(px(14.))
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(t.text_3))
                    .child(title)
                    .child(
                        div()
                            .text_color(rgb(t.text_dim))
                            .child(rows.len().to_string()),
                    )
                    .into_any_element(),
            );
            lines.extend(rows.iter().map(|&i| self.child_row(list, i, cx)));
        }
        let rows = div()
            .id("children-list")
            .role(gpui::Role::ListBox)
            .aria_label(i18n::tr("pane.children"))
            .w_full()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&list.scroll)
            .children(lines);
        let panel = div()
            .relative()
            .w_full()
            .max_h_full()
            .flex()
            .flex_col()
            .bg(rgb(t.item))
            .border_b_1()
            .border_color(rgb(t.rule_strong))
            // A press on the list does not reach the terminal under it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(rows)
            .child(self.overlay_scrollbar(&list.scroll));
        Some(
            div()
                .id("children-overlay")
                .size_full()
                .flex()
                .flex_col()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.close_child_list();
                        window.focus(&this.focus, cx);
                        cx.notify();
                    }),
                )
                .child(panel)
                .into_any_element(),
        )
    }

    fn child_row(&self, list: &List, index: usize, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let s = &self.screens[index];
        let id = s.info.id.as_str();
        let shown = list.shown.as_deref() == Some(id);
        let lit = list.lit.as_deref() == Some(id);
        let kind = icons::agent_kind(&s.info);
        let waiting = s.info.state == SessionState::Waiting;
        let name = s.name();
        let task = self.pane_task(id);
        let label = if task.is_empty() {
            name.clone()
        } else {
            format!("{name} · {task}")
        };
        let (label, pencil) = self.row_draft(Some(&s.info), label);
        let own = id.to_owned();
        Button::new(SharedString::from(format!("child:{id}")))
            .focusable(false)
            .role(gpui::Role::ListBoxOption)
            .accessibility_label(label)
            .relative()
            .w_full()
            .h(px(ROW_H))
            .flex_none()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_start()
            .pl(px(14.))
            .pr(px(14.))
            .gap(px(9.))
            .cursor_pointer()
            .when(waiting, |d| d.bg(rgb(t.waiting_bg)))
            .when(lit && !waiting, |d| d.bg(t.row_sel()))
            .when(!lit && !waiting, |d| d.hover(|s| s.bg(t.hover())))
            .child(
                svg()
                    .path(icons::path(kind))
                    .size(px(14.))
                    .flex_none()
                    .text_color(rgb(t.ink(icons::agent_color(kind)))),
            )
            .child(
                div()
                    .flex_none()
                    .max_w(gpui::relative(0.6))
                    .truncate()
                    .text_size(px(13.))
                    .font_weight(if shown {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(rgb(if waiting { t.waiting_text } else { t.text }))
                    .child(name),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(rgb(if waiting { t.waiting_text } else { t.text_3 }))
                    .child(task),
            )
            .children(pencil)
            .children(self.state_mark(&s.info))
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
            .on_click(cx.listener(move |this, _, window, cx| {
                this.pick_child(&own);
                window.focus(&this.focus, cx);
                cx.notify();
            }))
            .into_any_element()
    }
}
