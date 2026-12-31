use super::{Action, COMPACT_WIDTH, Item, SECTION_HEIGHT, Section, row_height};
use crate::{
    Workspace,
    i18n::{self, local, tr},
    icons,
    tree::rgba_of,
};
use gpui::{
    AnyElement, Context, FontWeight, SharedString, Window, base::Button, div, phi, prelude::*, px,
    rgb, svg,
};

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

    fn mission_schedule_row(&self, row: &Item, width: f32, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let compact = width < COMPACT_WIDTH;
        let board = &self.mission.schedules;
        let lit = !board.add && board.lit.as_ref() == Some(&row.key);
        let (state, icon, ink) = match row.section {
            Section::Needs if row.waiting => (tr("topbar.waiting"), Some("bell"), t.waiting_text),
            Section::Needs => (tr("schedules.stateFailed"), Some("failed"), t.error_text),
            Section::Running => (tr("schedules.stateRunning"), Some("working"), t.working),
            Section::Paused => (tr("schedules.statePaused"), None, t.text_dim),
            Section::Completed => (row.section.title(), Some("ok"), t.text_3),
            Section::Next if row.continuous => {
                (local("Continuous", "Continua", "连续运行"), None, t.text_2)
            }
            Section::Next if row.next.is_empty() => (row.section.title(), None, t.text_3),
            Section::Next => (row.next.as_str(), None, t.text_2),
        };
        let next = if row.next.is_empty() || row.section == Section::Next {
            String::new()
        } else {
            i18n::arg("schedules.nextAt", "at", &row.next)
        };
        let status = div()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .when(!compact, |d| d.flex_none().w(px(145.)))
            .text_size(px(12.))
            .text_color(rgb(ink))
            .when_some(icon, |d, name| {
                d.child(
                    svg()
                        .path(icons::path(name))
                        .size(px(14.))
                        .flex_none()
                        .text_color(rgb(ink)),
                )
            })
            .child(div().min_w_0().truncate().child(state.to_owned()));
        let name = div()
            .truncate()
            .font_weight(FontWeight::SEMIBOLD)
            .child(row.name.clone());
        let scope = div()
            .truncate()
            .text_size(px(12.))
            .text_color(rgb(t.text_3))
            .child(row.scope.clone());
        let detail = div()
            .truncate()
            .text_size(px(12.))
            .text_color(rgb(t.text_2))
            .child(row.detail.clone());
        let time = div()
            .min_w_0()
            .truncate()
            .text_size(px(12.))
            .text_color(rgb(t.text_3))
            .child(next.clone());
        let content = if compact {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(status)
                        .when(!next.is_empty(), |d| d.child(time)),
                )
                .child(name)
                .child(scope)
                .child(detail)
        } else {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(status)
                .child(
                    div()
                        .flex_none()
                        .w(px(38.))
                        .flex()
                        .items_center()
                        .when_some(row.badge.clone(), |d, (short, color)| {
                            d.child(
                                div()
                                    .flex_none()
                                    .px(px(6.))
                                    .rounded(px(4.))
                                    .bg(rgba_of(color, 0.14))
                                    .text_color(rgb(color))
                                    .font_family("JetBrains Mono")
                                    .text_size(px(11.))
                                    .child(short),
                            )
                        }),
                )
                .child(
                    div()
                        .w(px((width * 0.24).min(320.)))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .child(name)
                        .child(scope),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(detail)
                        .when(!next.is_empty(), |d| d.child(time)),
                )
        };
        let key = row.key.clone();
        let id = format!("mission-schedule:{}:{}", key.route, key.uid);
        let action = row.action;
        let action_key = key.clone();
        let menu_key = key.clone();
        let line = div()
            .id(SharedString::from(id.clone()))
            .role(gpui::Role::ListBoxOption)
            .aria_label(format!(
                "{} · {} · {} · {}",
                row.name, row.scope, state, row.detail
            ))
            .aria_selected(lit)
            .when(lit, |d| d.aria_active_descendant())
            .flex_none()
            .flex()
            .items_center()
            .h(px(row_height(compact)))
            .line_height(px(18.))
            .cursor_pointer()
            .bg(rgb(if row.waiting { t.waiting_bg } else { t.item }))
            .when(lit, |d| {
                d.border_l_2()
                    .border_color(rgb(t.sel_bar))
                    .when(!row.waiting, |d| d.bg(t.row_sel()))
            })
            .when(!lit && !row.waiting, |d| d.hover(|s| s.bg(t.hover())))
            .child(
                Button::new(format!("{id}:edit"))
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
                    .pl(px(if lit { 14. } else { 16. }))
                    .pr(px(if action == Action::Edit { 16. } else { 8. }))
                    .gap(px(8.))
                    .line_height(px(18.))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.activate_schedule(&key, Action::Edit, false, cx);
                        cx.notify();
                    }))
                    .child(content)
                    .when(action == Action::Edit, |d| {
                        d.child(
                            svg()
                                .path(icons::path("chevron"))
                                .size(px(14.))
                                .flex_none()
                                .text_color(rgb(t.text_3))
                                .with_transformation(gpui::Transformation::rotate(gpui::radians(
                                    -std::f32::consts::FRAC_PI_2,
                                ))),
                        )
                    }),
            )
            .when(action != Action::Edit, |d| {
                d.child(
                    self.std_btn(format!("{id}:action"))
                        .accessibility_label(format!("{} · {}", action.label(), row.name))
                        .flex_none()
                        .mr(px(16.))
                        .h(px(28.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .text_size(px(12.))
                        .child(action.label())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.activate_schedule(&action_key, action, false, cx);
                            cx.notify();
                        })),
                )
            })
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                    this.mission_schedule_menu(menu_key.clone(), e.position);
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        self.tip(
            line,
            format!("{} · {} · {} · {}", row.name, row.scope, state, row.detail),
        )
        .into_any_element()
    }

    fn schedule_list(&self, width: f32, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let board = &self.mission.schedules;
        let route = self.hosts.generation;
        let host = self.shown_host_name();
        let title = tr("schedules.new");
        let add = self
            .std_btn("mission-schedule-add")
            .focusable(true)
            .track_focus(board.add_focus.get_or_init(|| cx.focus_handle()))
            .tab_stop(false)
            .h(px(32.))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(6.))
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
        let head = self
            .mission_schedule_header()
            .gap(px(10.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(16.))
                    .child(tr("ledger.tabSchedules")),
            )
            .child(
                div()
                    .text_color(rgb(t.text_3))
                    .child(board.rows.len().to_string()),
            )
            .when(width > 540., |d| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(t.text_3))
                        .child(crate::mission::clock_time(crate::mission::now_ms())),
                )
            })
            .child(div().flex_1())
            .when(self.schedule_unavailable().is_none(), |d| {
                d.child(self.tip(add, format!("{title} · {host}")))
            });
        let mut list = div()
            .id("mission-schedule-list")
            .role(gpui::Role::ListBox)
            .when_some(
                board
                    .rows
                    .iter()
                    .position(|row| !board.add && Some(&row.key) == board.lit.as_ref()),
                |list, index| {
                    // Only schedule rows contribute direct option nodes.
                    list.a11y_synthetic_children(move |builder| {
                        let list = builder.parent_node();
                        if let Some(&row) = list.children().get(index) {
                            list.set_active_descendant(row);
                        }
                    })
                },
            )
            .aria_label(tr("ledger.tabSchedules"))
            .track_focus(board.list_focus.get_or_init(|| cx.focus_handle()))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.mission.schedules.add = false;
                    cx.notify();
                }),
            )
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&board.scroll)
            .flex()
            .flex_col()
            .children(board.faults.iter().map(|message| {
                div()
                    .flex_none()
                    .px(px(16.))
                    .py(px(6.))
                    .text_color(rgb(t.error_text))
                    .child(message.clone())
            }));
        if board.rows.is_empty() && board.faults.is_empty() {
            list = list.child(
                div()
                    .px(px(16.))
                    .py(px(8.))
                    .text_color(rgb(t.text_3))
                    .child(if board.query.is_empty() {
                        tr("schedules.none")
                    } else {
                        local(
                            "No matching schedules.",
                            "No hay programaciones coincidentes.",
                            "没有匹配的计划。",
                        )
                    }),
            );
        }
        for group in board.rows.chunk_by(|a, b| a.section == b.section) {
            list = list.child(
                div()
                    .h(px(SECTION_HEIGHT))
                    .bg(rgb(t.head))
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(16.))
                    .text_size(px(12.))
                    .text_color(rgb(t.text_3))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(group[0].section.title()),
                    )
                    .child(group.len().to_string()),
            );
            for row in group {
                list = list.child(
                    div()
                        .flex_none()
                        .border_b_1()
                        .border_color(rgb(t.rule))
                        .child(self.mission_schedule_row(row, width, cx)),
                );
            }
        }
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .line_height(phi())
            .text_size(px(13.))
            .text_color(rgb(t.text))
            .map(|d| self.schedule_keys(d, cx))
            .child(head)
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(list)
                    .child(self.thin_scrollbar(&board.scroll)),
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
        let board = &mut self.mission.schedules;
        let compact = (width > sheet_width).then_some(width - sheet_width < COMPACT_WIDTH);
        if board.compact != compact {
            board.compact = compact;
            if compact.is_some()
                && !board.add
                && let Some(i) = board
                    .rows
                    .iter()
                    .position(|r| Some(&r.key) == board.lit.as_ref())
            {
                board.reveal(i);
            }
        }
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .when(width > sheet_width, |d| {
                d.child(self.schedule_list(width - sheet_width, cx))
            })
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
