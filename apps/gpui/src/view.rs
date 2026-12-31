//! The window around the tree: top bar, panes, status bar and menus, as
//! `styles/shell*.css`, `styles/terminal.css` and `styles/menus.css` draw them.
use crate::i18n;
use alacritty_terminal::selection::{Selection, SelectionType};
use gpui::{
    base::{Button, Progress, ProgressIndicator, ProgressTrack},
    prelude::*,
    *,
};
use skiff_core::{
    group::{Layout, SplitDir},
    session::{SessionInfo, SessionState},
    watch::{self, Hold},
};

use crate::{Keys, Workspace, daemon::Command, icons, mission::Counts, tree::rgba_of};

/// The pane head; the terminal keeps 8px above and below, 16px at the sides.
const HEAD: f32 = 40.;

pub(crate) struct CopyNotice {
    route: u64,
    session: String,
    sequence: usize,
    _timer: Task<()>,
}

pub(crate) fn resize_split(layout: &mut Layout, path: &str, at: Bounds<Pixels>, to: Point<Pixels>) {
    let mut node = layout;
    for step in path.chars() {
        let Layout::Split { a, b, .. } = node else {
            return;
        };
        node = if step == 'a' { a } else { b };
    }
    if let Layout::Split { dir, ratio, .. } = node {
        let part = if *dir == SplitDir::Row {
            (to.x - at.origin.x) / at.size.width
        } else {
            (to.y - at.origin.y) / at.size.height
        };
        if part.is_finite() {
            *ratio = part.clamp(0.1, 0.9);
        }
    }
}

impl Workspace {
    pub(crate) fn progress_bar(
        &self,
        id: &'static str,
        label: String,
        percent: f32,
        ink: u32,
    ) -> Progress {
        let percent = percent.clamp(0., 100.);
        Progress::new(id)
            .accessibility_label(label)
            .value(percent)
            .w_full()
            .h(px(2.))
            .flex_none()
            .child(
                ProgressTrack::new()
                    .size_full()
                    .bg(rgb(self.tokens.rule))
                    .child(
                        ProgressIndicator::new()
                            .h_full()
                            .w(relative(percent / 100.))
                            .bg(rgb(ink)),
                    ),
            )
    }

    pub(crate) fn show_copy_notice(&mut self, id: String, cx: &mut Context<Self>) {
        // Replacing the notice cancels its timer. Give a repeated copy a new live node.
        let sequence = self.copy_notice.take().map_or(0, |last| last.sequence + 1);
        if !self.painted(&id) {
            return;
        }
        let timer = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1600))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.copy_notice = None;
                cx.notify();
            });
        });
        self.copy_notice = Some(CopyNotice {
            route: self.hosts.generation,
            session: id,
            sequence,
            _timer: timer,
        });
    }

    pub(crate) fn terminal_mouse(
        &self,
        mut body: Div,
        id: String,
        tool: bool,
        cx: &Context<Self>,
    ) -> Div {
        let route = self.hosts.generation;
        for button in [MouseButton::Left, MouseButton::Middle] {
            let id = id.clone();
            body = body.on_mouse_down(
                button,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    if route != this.hosts.generation || this.hosts.down {
                        return;
                    }
                    this.mouse_capture = None;
                    let paste = cfg!(target_os = "linux")
                        && button == MouseButton::Middle
                        && this.pointer_screen(&id).is_some_and(|s| {
                            s.bounds.contains(&e.position) && (!s.tracking() || e.modifiers.shift)
                        });
                    if button == MouseButton::Left || paste {
                        if tool {
                            this.keys = Keys::Peek;
                        } else {
                            this.kbd = false;
                            this.select(&id);
                            this.current = Some(format!("session:{id}"));
                            this.keys = Keys::Terminal;
                        }
                        window.focus(&this.focus, cx);
                        cx.notify();
                        #[cfg(target_os = "linux")]
                        if paste {
                            return this.paste_primary(cx);
                        }
                    }
                    let Some(screen) = this.pointer_screen(&id) else {
                        return;
                    };
                    if !screen.bounds.contains(&e.position) {
                        return;
                    }
                    if screen.tracking() && !e.modifiers.shift {
                        screen.term.selection = None;
                        this.mouse_capture = Some((route, id.clone(), button));
                        this.report_mouse(
                            route,
                            &id,
                            e.position,
                            e.modifiers,
                            u8::from(button == MouseButton::Middle),
                            false,
                        );
                    } else if button == MouseButton::Left {
                        let (p, side) = screen.hit(e.position);
                        let ty = match e.click_count {
                            2 => SelectionType::Semantic,
                            3 => SelectionType::Lines,
                            _ => SelectionType::Simple,
                        };
                        screen.term.selection = Some(Selection::new(ty, p, side));
                        #[cfg(target_os = "linux")]
                        screen.publish_selection(cx);
                        this.dragging = Some(id.clone());
                    }
                }),
            );
        }
        body.on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, _| {
            if e.pressed_button.is_none()
                && this
                    .pointer_screen(&id)
                    .is_some_and(|s| s.bounds.contains(&e.position))
            {
                this.report_mouse(route, &id, e.position, e.modifiers, 35, false);
            }
        }))
    }

    fn pointer_screen(&mut self, id: &str) -> Option<&mut crate::Screen> {
        self.screens
            .iter_mut()
            .chain(&mut self.tools)
            .find(|s| s.info.id == id)
    }

    fn report_mouse(
        &mut self,
        route: u64,
        id: &str,
        pos: Point<Pixels>,
        mods: Modifiers,
        code: u8,
        release: bool,
    ) {
        if route == self.hosts.generation
            && !self.hosts.down
            && let Some(bytes) = self
                .pointer_screen(id)
                .and_then(|s| s.mouse(pos, mods, code, release))
            && let Err(err) = self.connection.client.input_now(
                id,
                bytes,
                false,
                skiff_core::protocol::InputOrigin::Terminal,
            )
        {
            self.error = Some(err.to_string());
        }
    }

    fn release_mouse(&mut self, e: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        if let Some((route, id, button)) = self.mouse_capture.take() {
            self.report_mouse(
                route,
                &id,
                e.position,
                e.modifiers,
                u8::from(button == MouseButton::Middle),
                true,
            );
        }
    }

    /// A count cell of the top bar: Waiting, the one lit cell, or Unread. A
    /// quiet button with a 28px rounded fill; a click goes to the next one.
    fn count_cell(
        &self,
        id: &'static str,
        icon: &'static str,
        label: &'static str,
        n: usize,
        waiting: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let (ink, mark) = if waiting {
            (t.waiting_text, t.waiting)
        } else {
            (t.text_3, t.text_3)
        };
        Button::new(id)
            .focusable(false)
            .group(id)
            .h_full()
            .flex_none()
            .line_height(phi())
            .px(px(2.))
            .cursor_pointer()
            .child(
                div()
                    .id("fill")
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(14.))
                    .rounded(px(6.))
                    .text_color(rgb(ink))
                    .when(waiting, |d| {
                        d.bg(rgb(t.waiting_bg)).font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!waiting, |d| {
                        d.group_hover(id, |s| s.bg(t.btn_fill()).text_color(rgb(t.text)))
                            .group_active(id, |s| s.bg(rgba_of(t.text, 0.14)))
                    })
                    .child(
                        svg()
                            .path(icons::path(icon))
                            .size(px(13.))
                            .text_color(rgb(mark)),
                    )
                    .child(label)
                    .child(num(n, ink)),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.next_attention(waiting);
                cx.notify();
            }))
            .into_any_element()
    }

    fn top_bar(&self, counts: Counts, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let t = self.tokens;
        let Counts { waiting, unread, .. } = counts;
        let cell = || div().h_full().flex().items_center().gap(px(8.)).px(px(16.));
        div()
            .h(px(48.))
            .flex_none()
            .flex()
            .items_center()
            .bg(self.panel(t.frame))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                cell()
                    .w(px(356.))
                    .flex_shrink(1.)
                    .font_family("Skiff Wordmark")
                    .text_size(px(17.))
                    .text_color(rgb(t.text))
                    .child("SKIFF"),
            )
            // With the window's own title bar, search and the main menu are in it.
            // Mission control's search takes the palette field's place while the board is open.
            .when(self.mission.open, |d| {
                d.child(self.mission_find(window, cx))
            })
            .when(!self.mission.open && !self.header_in_title(), |d| {
                d.child(self.search_cell(window, cx))
            })
            .child(div().flex_1())
            .when(waiting > 0, |d| {
                d.child(self.count_cell("next-waiting", "bell", i18n::tr("topbar.waiting"), waiting, true, cx))
            })
            .when(unread > 0, |d| {
                d.child(self.count_cell("next-unread", "flag", i18n::tr("topbar.unread"), unread, false, cx))
            })
            // The Host this window shows. A press opens the Hosts panel.
            .child(self.host_cell(cx))
            .when(
                self.menu_now == "header-bar" && !self.header_in_title(),
                |d| d.child(self.menu_button(cx)),
            )
            .children(self.update_badge(cx))
            .children(self.daemon_badge(cx))
            .child(
                self.tip(
                    self.icon_btn("open-settings", "gear", i18n::tr("cmd.settings"), 14., (28., 28.))
                        .w(px(40.))
                        .h_full(),
                    i18n::tr("cmd.settings"),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open_settings(cx);
                    cx.notify();
                })),
            )
    }

    /// The same height offsets both the pane area and its divider hit targets.
    fn error_height(&self, window: &Window) -> f32 {
        let Some(message) = self.error.as_ref().or(self.cli_notice.as_ref()) else {
            return 0.;
        };
        let buttons = if self.recent_fault() || self.picker_fault() || self.offers_find_tool() {
            2.
        } else {
            1.
        };
        let width = f32::from(window.viewport_size().width) - 16. - buttons * (16. + 144.);
        let text = message.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut wrapper = window.text_system().line_wrapper(font("Inter"), px(13.));
        let lines = 1 + wrapper
            .wrap_line(
                &[LineFragment::text(&text)],
                px(width.max(8.)),
                IndentAdjustment::NoIndent,
            )
            .count();
        (lines as f32 * 18. + 17.).max(40.)
    }

    fn recent_fault(&self) -> bool {
        self.failed_recent
            .as_ref()
            .is_some_and(|(error, _)| self.error.as_ref() == Some(error))
    }

    /// ui/alerts.ts keeps the latest fault above the body until dismissed.
    fn error_band(&self, cx: &Context<Self>) -> Option<Div> {
        let message = self.error.as_ref().or(self.cli_notice.as_ref())?;
        let notice = self.error.is_none();
        let t = self.tokens;
        let bg = crate::theme::mix(t.bg, t.error, if t.light { 0.1 } else { 0.14 });
        let hover = crate::theme::mix(t.bg, t.error, if t.light { 0.16 } else { 0.2 });
        let rule = crate::theme::mix(t.bg, t.error, 0.4);
        let (bg, hover, rule) = if notice {
            (t.bg_panel, t.bg_raised, t.rule)
        } else {
            (bg, hover, rule)
        };
        let control = |id: &'static str, label: &'static str| {
            Button::new(id)
                .accessibility_label(label)
                .self_stretch()
                .flex_none()
                .w(px(144.))
                .flex()
                .items_center()
                .justify_center()
                .border_l_1()
                .border_color(rgb(rule))
                .cursor_pointer()
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .hover(move |s| s.bg(rgb(hover)))
                .child(label)
        };
        let button = |id, label, forget: bool| {
            control(id, label).on_click(cx.listener(move |this, _, _, cx| {
                this.cli_notice = None;
                if forget && this.picker_fault() {
                    this.check_picker_host(cx);
                } else {
                    this.dismiss_fault(forget);
                }
                cx.notify();
            }))
        };
        Some(
            div()
                .flex_none()
                .min_h(px(40.))
                .flex()
                .items_center()
                .gap(px(16.))
                .pl(px(16.))
                .bg(rgb(bg))
                .border_b_1()
                .border_color(rgb(rule))
                .text_color(rgb(if notice { t.text } else { t.error_text }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .py(px(8.))
                        .line_height(px(18.))
                        .child(message.split_whitespace().collect::<Vec<_>>().join(" ")),
                )
                .when(self.offers_find_tool(), |d| {
                    d.child(
                        control("find-tool", i18n::tr("peek.findTool"))
                            .on_click(cx.listener(|this, _, _, cx| this.find_tool(cx))),
                    )
                })
                .when(self.recent_fault(), |d| {
                    d.child(button("remove-recent", i18n::tr("workspace.removeRecent"), true))
                })
                .when(self.picker_fault(), |d| {
                    if self.picker_needs_update() {
                        d.child(button(
                            "update-picker-host",
                            crate::i18n::tr("skiffAgent.updateSkiff"),
                            true,
                        ))
                    } else {
                        d.child(button("start-picker-host", i18n::tr("picker.start"), true))
                    }
                })
                .child(button("dismiss-error", i18n::tr("alert.dismiss"), false)),
        )
    }

    /// Copy just the pid. A second click restarts the feedback timer.
    fn pid_copy(&self, pid: i32, window: &mut Window, cx: &mut Context<Self>) -> Button {
        let t = self.tokens;
        let timer = window.use_keyed_state(("pid-copy", pid as usize), cx, |_, _| None::<Task<()>>);
        let copied = timer.read(cx).is_some();
        let button = Button::new("copy-pid")
            .accessibility_label(i18n::arg("daemon.copyPidN", "pid", &pid))
            .relative()
            .flex_none()
            .size(px(20.))
            .ml(px(-2.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_color(rgb(if copied { t.ok } else { t.text_3 }))
            .when(!copied, |b| b.hover(move |s| s.text_color(rgb(t.text))))
            .child(svg().path(icons::path("code-copy")).size(px(12.)))
            .on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(pid.to_string()));
                timer.update(cx, |task, cx| {
                    *task = Some(cx.spawn(async move |timer, cx| {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(1200))
                            .await;
                        let _ = timer.update(cx, |task, cx| {
                            *task = None;
                            cx.notify();
                        });
                    }));
                    cx.notify();
                });
            });
        self.tip(button, if copied { i18n::tr("daemon.copied") } else { i18n::tr("daemon.copyPid") })
    }

    /// Drop whole items in the order used by workspace/status.ts.
    fn status_bar(&self, counts: Counts, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let t = self.tokens;
        let counts = [
            i18n::tn("status.sessions", self.screens.len(), &[]),
            i18n::tn("status.waiting", counts.waiting, &[]),
            i18n::tn("status.unread", counts.unread, &[]),
            i18n::tn("status.working", counts.working, &[]),
        ].join(" · ");
        let daemon = self.daemon_label();
        let pid = self.connection.client.daemon_pid
            .filter(|_| !self.remote() && !self.hosts.down && !self.connection.hung);
        let socket = match pid {
            Some(pid) => crate::i18n::fill(crate::i18n::tr("daemon.socketPid"),
                &[("socket", &self.socket), ("pid", &pid.to_string())]),
            None => self.socket.clone(),
        };
        let memory = match self.memory {
            Some(mb) if mb >= 1024 => format!("{:.1} GB", mb as f64 / 1024.),
            Some(mb) => format!("{mb} MB"),
            None => i18n::tr("memory.unknown").into(),
        };
        let name = self.workspace_name();
        let missing = self.workspace_missing();
        let lost = missing.len();
        let mark = self.workspace_mark(lost);
        let mut tip = name.clone();
        if let Some(doc) = &self.workspace {
            tip = doc.path.display().to_string();
            if let Some(error) = &doc.failed {
                tip.push_str(&format!("\n{error}"));
            }
            for (fleet, reference, why) in missing {
                let key = if fleet { "workspace.missingFleet" } else { "workspace.missingProject" };
                tip.push('\n');
                tip.push_str(&i18n::fill(i18n::tr(key), &[("ref", &reference), ("why", &why)]));
            }
        }
        let width = |text: &str, family: &'static str| {
            let run = TextRun {
                len: text.len(),
                font: font(family),
                color: black(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line =
                window
                    .text_system()
                    .shape_line(text.to_owned().into(), px(12.), &[run], None);
            f32::from(line.width()).ceil()
        };
        let mark_width = mark
            .as_ref()
            .map_or(0., |(label, _)| 6. + width(label, "Inter"));
        let workspace_width = (width(&name, "Inter") + mark_width).min(200.);
        // The debug badge and its gap replace the usual left padding.
        const DEV_WIDTH: f32 = 72.;
        let dev = cfg!(debug_assertions);
        let inset = if dev { DEV_WIDTH + 20. } else { 16. };
        let left = inset + 7. + 6. + width(&daemon, "Inter") + 20.;
        let at = point(px(left), window.viewport_size().height - px(24.));
        // The spacer always has a gap before it. Each optional item adds one gap.
        let room = f32::from(window.viewport_size().width) - left - workspace_width - 20. - 16.;
        let room = room - 20. - 13. - 6. - width(&memory, "JetBrains Mono");
        let trace = self.latency.indicator();
        let room = room - trace.as_ref().map_or(0., |label| width(label, "Inter") + 33.);
        let show_memory = room >= 0.;
        let room = room - 20. - width(&counts, "Inter");
        let show_counts = room >= 0.;
        let show_socket =
            room >= 20. + width(&socket, "JetBrains Mono") + if pid.is_some() { 24. } else { 0. };
        let mut label = i18n::arg("workspace.statusLabel", "name", &name);
        if let Some((text, warn)) = &mark {
            let state = if *warn {
                text.to_lowercase()
            } else {
                i18n::tn("workspace.sayNotFound", lost, &[])
            };
            label.push_str(&format!(", {state}"));
        }
        let switcher = Button::new("ws-status")
            .accessibility_label(label)
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .max_w(px(200.))
            .cursor_pointer()
            .text_color(rgb(t.text_2))
            .hover(move |s| s.text_color(rgb(t.text)))
            .child(div().min_w_0().truncate().child(name))
            .children(mark.map(|(text, warn)| {
                div()
                    .flex_none()
                    .text_color(rgb(if warn { t.waiting_text } else { t.text_3 }))
                    .child(text)
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.workspace_menu(at);
                cx.notify();
            }));
        let item = || {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .whitespace_nowrap()
        };
        div()
            .h(px(32.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(20.))
            .pl(px(if dev { 0. } else { 16. }))
            .pr(px(16.))
            .overflow_hidden()
            .bg(self.panel(t.frame))
            .border_t_1()
            .border_color(rgb(t.rule))
            .text_size(px(12.))
            .text_color(rgb(t.text_3))
            .when(dev, |bar| {
                let badge = div()
                    .id("dev-badge")
                    .relative()
                    .flex_none()
                    .self_stretch()
                    .w(px(DEV_WIDTH))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgb(t.waiting_bg))
                    .border_r_1()
                    .border_color(rgb(t.rule))
                    .text_color(rgb(t.waiting_text))
                    .font_family("JetBrains Mono")
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(11.))
                    .gap(px(11. * 0.08))
                    .aria_label("DEV")
                    .children(["D", "E", "V"]);
                bar.child(self.tip(badge, "Development build"))
            })
            .child(
                item()
                    .child(div().size(px(7.)).rounded_full().bg(rgb(if self.hosts.down || self.connection.hung { t.error } else { t.working })))
                    .child(daemon),
            )
            .child(self.tip(switcher, tip))
            .when(show_counts, |d| d.child(item().child(counts)))
            .children(trace.map(|label| self.trace_indicator(label, cx)))
            .child(div().flex_1())
            .when(show_memory, |d| {
                d.child(
                    item()
                        .font_family("JetBrains Mono")
                        .text_color(rgb(t.text_dim))
                        .child(
                            svg()
                                .path(icons::path("memory"))
                                .size(px(13.))
                                .text_color(rgb(t.text_dim)),
                        )
                        .child(memory),
                )
            })
            .when(show_socket, |d| {
                d.child(
                    item()
                        .font_family("JetBrains Mono")
                        .text_color(rgb(t.text_dim))
                        .child(socket)
                        .when_some(pid, |d, pid| d.child(self.pid_copy(pid, window, cx))),
                )
            })
    }

    fn zoom_badge(&self, pane: Option<&str>) -> Option<Div> {
        let badge = self
            .zoom_badge
            .as_ref()
            .filter(|b| b.pane.as_deref() == pane)?;
        let t = self.tokens;
        Some(
            div()
                .absolute()
                .top(px(12.))
                .w_full()
                .flex()
                .justify_center()
                .child(
                    div()
                        .bg(rgb(t.bg_raised))
                        .border_1()
                        .border_color(rgb(t.rule_strong))
                        .px(px(10.))
                        .py(px(4.))
                        .font_family("JetBrains Mono")
                        .text_size(px(12.))
                        .child(badge.text.clone()),
                ),
        )
    }

    /// Keep drag and keyboard state current even when no sidebar rows mount.
    fn settle_sidebar(&mut self, chrome: bool, cx: &Context<Self>) {
        if !cx.has_active_drag() {
            self.tree_drop = None;
        }
        if let Some(drop) = &self.tree_drop {
            self.drop_label.borrow_mut().clone_from(&drop.label);
        } else {
            self.drop_label.borrow_mut().clear();
        }
        if !chrome && self.keys == Keys::Tree {
            self.keys = Keys::Terminal;
        }
    }

    /// Choose the surface before constructing headers, canvases and listeners.
    /// A pending Peek without a card still shows the underlying panes.
    fn terminal_area(&mut self, window: &Window, cx: &Context<Self>) -> AnyElement {
        if let Some(preview) = self.peek_view(cx) {
            return preview;
        }
        if let Some(i) = self.maximized.as_deref().and_then(|id| self.find(id)) {
            return self.pane(i, cx);
        }
        // A Skipper group: one region for each Skipper, all of the shown Host.
        if let Some(group) = self.skipper_group_layout() {
            let at = self.pane_bounds(window);
            let mut dock = None;
            if let Some((path, room)) = self.skipper_group_region(at) {
                let (width, grid) = self.child_dock(
                    f32::from(room.size.width),
                    f32::from(room.size.height),
                    cx,
                );
                dock = grid.map(|grid| (path, width, grid));
            }
            return self.layout(&group, "", at, dock, cx);
        }
        if let Some(split) = self.ledger_split() {
            let at = self.pane_bounds(window);
            let (w, h) = (f32::from(at.size.width), f32::from(at.size.height));
            let (width, dock) = self.child_dock(w, h, cx);
            let dock = dock.map(|dock| (String::new(), width, dock));
            return self.layout(&split, "", at, dock, cx);
        }
        if let Some(group) = self.shown_group() {
            return self.layout(&group.layout, "", self.pane_bounds(window), None, cx);
        }
        match self.active_index() {
            Some(i) => self.pane(i, cx),
            None if self.awaiting_selection => div().size_full().into_any_element(),
            None => self.welcome(cx),
        }
    }

    pub(crate) fn pane_bounds(&self, window: &Window) -> Bounds<Pixels> {
        let (w, h) = self.area_size(window);
        let origin = if self.modes_on() {
            point(px(0.), px(self.title_h() + self.menu_bar_height()))
        } else {
            point(px(284.), px(self.title_h() + 48. + self.menu_bar_height()))
        };
        let origin = origin + point(px(0.), px(self.error_height(window)));
        Bounds::new(origin, size(px(w), px(h)))
    }

    pub(crate) fn has_live_input(&self, s: &SessionInfo) -> bool {
        !self.hosts.down && !self.connection.hung && !s.retiring
            && s.state != SessionState::Done && s.agent_exit.is_none() && s.exit_code.is_none()
    }

    fn pane_indicators(&self, s: &SessionInfo) -> AnyElement {
        let t = self.tokens;
        let kind = icons::agent_kind(s);
        let marks = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .min_w_0()
            .child(
                svg()
                    .path(icons::path(kind))
                    .size(px(14.))
                    .flex_none()
                    .text_color(rgba_of(
                        t.ink(icons::agent_color(kind)),
                        if s.state == SessionState::Done { 0.5 } else { 1. },
                    )),
            )
            .children(self.state_mark(s));
        let watched = self.has_own_row(s);
        if !self.has_live_input(s) || (!watched && !s.draft) {
            return marks.into_any_element();
        }
        // The label describes the input. The tooltip explains delivery holds.
        let label = if s.draft {
            Some("watchInput.draft")
        } else {
            s.recent_person_input.map(|_| "watchInput.ready")
        };
        let reason = match watch::hold(s, s.recent_person_input == Some(true)) {
            _ if !watched => "watchInput.unsent",
            Some(Hold::Working) => "watchInput.working",
            Some(Hold::Waiting) => {
                let approval = s.waiting_cause.as_deref() == Some("prompt")
                    || s.program_status.as_ref().is_some_and(|p| {
                        !p.ended && p.state == "blocked" && p.kind.as_deref() == Some("permission")
                    });
                if approval { "watchInput.approval" } else { "watchInput.waiting" }
            }
            Some(Hold::Exited) => return marks.into_any_element(),
            Some(Hold::OpenTurn) => "watchInput.turn",
            Some(Hold::Foreground) => "watchInput.foreground",
            Some(Hold::Draft) => "watchInput.unsent",
            Some(Hold::RecentInput) => "watchInput.recent",
            None if s.recent_person_input.is_none() => "watchInput.unavailable",
            None => "watchInput.clear",
        };
        let id = SharedString::from(format!("watch-input:{}:{reason}", s.id));
        let tip = i18n::tr(reason);
        // With no input label, keep the hold reason on the existing indicators.
        let Some(label) = label else {
            return self.tip(marks.relative().id(id), tip).into_any_element();
        };
        let tag = div()
            .id(id)
            .relative()
            .min_w_0()
            .truncate()
            .rounded(px(crate::theme::SMALL_RADIUS))
            .px(px(6.))
            .line_height(px(18.))
            .text_size(px(11.))
            .font_weight(FontWeight::MEDIUM)
            .bg(t.hover())
            .text_color(rgb(t.text_2))
            .child(i18n::tr(label));
        marks.child(self.tip(tag, tip)).into_any_element()
    }

    fn pane(&self, i: usize, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let s = &self.screens[i];
        let id = s.info.id.clone();
        let active = self.active.as_deref() == Some(id.as_str());
        let colors = self.glass_term(self.term_colors(&s.info));
        let pane_bg = colors.bg;
        let glass = self.pane_ground(pane_bg);
        let place = self.session_place(&s.info);
        let pc = self.project_color(place.map(|p| &self.projects[p.project]));
        let waiting = s.info.state == SessionState::Waiting;
        let view = cx.entity();
        let surface_id = id.clone();
        let route = self.hosts.generation;
        let surface = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                view.update(cx, |this, cx| {
                    if this.hosts.generation != route {
                        return;
                    }
                    let Some(i) = this.find(&surface_id) else {
                        return;
                    };
                    // The front window sizes the PTY. A background window follows
                    // its dimensions without sending a competing resize.
                    let foreground = window.is_window_active() && !this.hosts.down;
                    // The pane's own text size, else the app's, and its cell width.
                    let face = this.face.clone();
                    let size = this.pane_font(&surface_id);
                    let owner = this.owns_grid(&surface_id);
                    let typing = this.focused_terminal(&surface_id);
                    #[cfg(any(target_os = "linux", target_os = "macos"))]
                    if foreground && this.notification_seen(&surface_id) {
                        this.screens[i].dismiss_notification();
                    }
                    let screen = &mut this.screens[i];
                    let size = screen.measure(bounds, &face, size, this.font_px, window);
                    // Only a pane actually drawn in the front window clears its mark.
                    if foreground
                        && active
                        && screen.info.unread
                        && this.settings.is_none()
                        && !this.mission.open
                        && this.peek.is_none()
                        && this
                            .connection
                            .commands
                            .try_send(Command::Seen(screen.info.id.clone()))
                            .is_ok()
                    {
                        screen.info.unread = false;
                        cx.notify();
                    }
                    screen.fit_grid(size, owner, &this.connection.commands);
                    let colors = colors.clone();
                    let screen = &mut this.screens[i];
                    screen.glass = glass;
                    let paint = this.latency.running().then(std::time::Instant::now);
                    screen.paint(typing, &face, &colors, window, cx);
                    if let Some(paint) = paint {
                        this.latency.drawn(route, &surface_id, paint, std::time::Instant::now());
                    }
                    this.visible_grids.push((route, surface_id));
                    if active && !this.marked.is_empty() && this.keys != Keys::Peek {
                        this.screens[i].paint_preedit(this.marked.clone(), face, &colors, window, cx);
                    }
                });
            },
        )
        .size_full();

        let offer = crate::resume::offer(&s.info, route);
        let note = status_note(&s.info);
        let done = s.info.state == SessionState::Done;
        // `.cell-head .title`: strong on the focused pane, quiet on the others.
        // A head that waits keeps the weight, and its amber words when unfocused.
        let selected = self.tree_selection.contains(&id);
        let title_color = if active || selected {
            t.text
        } else if waiting {
            t.waiting_text
        } else {
            t.text_3
        };
        // settle_modes already counted the group's live panes and verified
        // membership for maximize. Peek can change the Ledger split afterwards.
        let grouped = self.shown_group().is_some();
        let child = self.ledger_split_child();
        let multi = if grouped { self.seen.len() > 1 } else { child.is_some() };
        let maximized = self.maximized.as_deref() == Some(id.as_str());
        let hidden = self.focus_mode || self.maximized.is_some();
        let head_group = SharedString::from(format!("head:{id}"));
        let (down_id, wheel_id, zoom_id, menu_id) =
            (id.clone(), id.clone(), id.clone(), id.clone());
        // Agents show their project's live Skipper, then the fleet's. Only a
        // Skipper's own face moves in the header.
        let face = if s.info.coordinator || s.info.skipper.is_some() {
            let scope = if s.info.coordinator {
                None
            } else {
                s.info.skipper.as_deref()
            };
            Some(self.face_as(
                scope,
                26.,
                crate::face::motion::Life::of_session(Some(s.info.state)),
            ))
        } else if s.info.role == skiff_core::session::Role::Agent {
            place.and_then(|at| {
                let project = &self.projects[at.project];
                let skipper = self
                    .skipper_of(&project.name)
                    .or_else(|| self.skipper_of(&format!("fleet:{}", project.fleet.as_ref()?)))?;
                let scope = self.screens[skipper].info.skipper.as_deref();
                Some(self.face_as(scope, 26., crate::face::motion::Life::Asleep))
            })
        } else {
            None
        };
        let regions = self.skipper_regions();
        let defer_focus = regions.as_ref().is_some_and(|row| row.member(&id).is_some())
            && !maximized
            && !self.peek_on();
        let mut head = div()
            .id(head_group.clone())
            .map(|d| match regions {
                Some(row) => self.region_header(d, &s.info, row, cx),
                None => self.session_drag(d, &s.info, false),
            })
            // Selecting on press would switch the Ledger and fold the
            // focused Skipper's split before the drag even starts.
            .when(defer_focus, |d| {
                d.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            })
            .group(head_group.clone())
            .flex_none()
            .h(px(HEAD))
            .flex()
            .items_center()
            .gap(px(10.))
            .pl(px(16.))
            // On the glass, the terminal's ground shows behind the head.
            .when_some(self.head_fill(waiting, pane_bg), |d, fill| d.bg(fill))
            .when(selected, |d| d.bg(rgba_of(t.working, 0.16)))
            .children(face)
            .text_size(px(12.))
            .text_color(rgb(t.text_2))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .font_weight(if active || waiting {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(rgba_of(title_color, if done { 0.5 } else { 1. }))
                    .child(self.task_title(&s.info)),
            )
            // The child of a Skipper split: its title opens the list of children.
            .children(self.child_picker(&id, cx))
            .child(self.pane_indicators(&s.info))
            .when_some(note, |d, n| {
                d.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(if waiting { t.waiting_text } else { t.text_3 }))
                        .child(n),
                )
            })
            .when_some(offer.as_ref(), |d, o| {
                d.child(div().min_w_0().truncate().text_color(rgb(t.text_3)).child(o.label()))
            })
            .child(div().flex_1())
            .children(offer.map(|o| self.resume_button(o, cx)))
            // The program's own progress, along the head's lower edge.
            .when_some(progress_of(&s.info), |d, n| {
                d.relative().child(
                    self.progress_bar(
                        "pane-progress",
                        self.task_title(&s.info),
                        f32::from(n),
                        t.working,
                    )
                    .absolute()
                    .left_0()
                    .bottom_0(),
                )
            })
            // A double-click zooms the pane: maximize in a split, focus mode alone.
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                if defer_focus {
                    if route != this.hosts.generation || this.hosts.down || this.find(&zoom_id).is_none() {
                        return;
                    }
                    this.kbd = false;
                    this.select(&zoom_id);
                    this.current = Some(format!("session:{zoom_id}"));
                    this.keys = Keys::Terminal;
                    window.focus(&this.focus, cx);
                    cx.notify();
                }
                if e.click_count() == 2 {
                    this.select(&zoom_id);
                    if this.shown_ids().len() > 1 {
                        this.toggle_maximize();
                    } else {
                        this.toggle_focus_mode();
                    }
                    cx.notify();
                }
            }));
        if let Some(notice) = &self.copy_notice
            && notice.route == route
            && notice.session == id
        {
            let copied = i18n::tr("gpui.terminalCopied");
            head = head.child(
                div()
                    .id(("copy-notice", notice.sequence))
                    .role(gpui::Role::Status)
                    .aria_label(copied)
                    .a11y_synthetic_children(|tree| {
                        tree.parent_node().set_live(accesskit::Live::Polite);
                    })
                    .flex_none()
                    .text_color(rgb(t.done))
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(copied),
            );
        }
        // The Skipper split: the split button with its child count, on the Skipper's head.
        head = head.children(self.split_button(&id, cx));
        // The buttons show on the focused pane and on a hovered head. They sit flush.
        if multi {
            head = head.child(self.head_button(
                &id,
                if maximized {
                    "view-restore"
                } else {
                    "view-maximize"
                },
                if maximized {
                    i18n::tr("cmd.restore")
                } else {
                    i18n::tr("cmd.maximize")
                },
                active,
                HeadAct::Maximize,
                cx,
            ));
        }
        head = head.child(self.head_button(
            &id,
            "view-focus",
            if hidden && !(multi && maximized) || self.focus_mode {
                i18n::tr("cmd.leaveFocusMode")
            } else {
                i18n::tr("cmd.focusMode")
            },
            active,
            HeadAct::Focus,
            cx,
        ));
        // The child of a Skipper split has a × too: it closes the split. It shows on every pane.
        let split_child = child.as_deref() == Some(id.as_str());
        if grouped || split_child {
            head = head.child(self.head_button(
                &id,
                "x",
                if grouped {
                    i18n::tr("pane.removeFromGroup")
                } else {
                    i18n::tr("pane.closeSplit")
                },
                active || split_child,
                HeadAct::Close,
                cx,
            ));
        }

        // A group row with the keys hides the pane's focus line.
        let group_picked = self
            .current
            .as_deref()
            .is_some_and(|c| c.starts_with("group:"))
            || self.keys == Keys::Tree && self.current_skipper_group().is_some();
        // The pane drops its line while the Ledger or child grid has the keys.
        let line = if active && !group_picked && !matches!(self.keys, Keys::Ledger | Keys::Children) {
            Some(pc)
        } else if waiting {
            Some(t.waiting)
        } else {
            None
        };
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(self.pane_fill(pane_bg))
            .map(|d| self.file_drop_target(d, &id, cx))
            .map(|d| self.terminal_mouse(d, down_id, false, cx))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    this.pane_menu(&menu_id, e.position);
                    window.focus(&this.focus, cx);
                    cx.notify();
                }),
            )
            .child(head)
            .child(
                div()
                    .id(SharedString::from(format!("terminal:{id}")))
                    .role(gpui::Role::Terminal)
                    .aria_label(i18n::local("Terminal input", "Entrada de terminal", "终端输入"))
                    .when(
                        active && self.keys == Keys::Terminal && self.terminal_accepts_text(),
                        |d| d.aria_active_descendant(),
                    )
                    .flex_1()
                    .min_h_0()
                    .py(px(8. * self.font_px / crate::screen::FONT_SIZE))
                    .overflow_hidden()
                    .on_scroll(cx.listener(move |this, e: &ScrollEvent, _, cx| {
                        if this.hosts.generation != route || this.hosts.down {
                            return;
                        }
                        let Some(i) = this.find(&wheel_id) else {
                            return;
                        };
                        cx.stop_propagation();
                        let selecting = this.dragging.as_ref() == Some(&wheel_id);
                        if let Some(bytes) = this.screens[i].scroll(e, selecting)
                            && let Err(err) = this.connection.client.input_now(
                                &wheel_id,
                                bytes,
                                false,
                                skiff_core::protocol::InputOrigin::Terminal,
                            )
                        {
                            this.error = Some(err.to_string());
                        }
                        cx.notify();
                    }))
                    .child(surface),
            )
            .children(self.upload_status(i))
            .children(self.file_drop_preview(i, HEAD, cx))
            .when(active, |d| d.children(self.trace_hud(&id)))
            .children(self.zoom_badge(Some(&id)))
            // The focused pane: a 2px line in the project color. A pane that waits: amber.
            .when(selected, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .border_2()
                        .border_color(rgb(t.working)),
                )
            })
            .when_some(line.filter(|_| !selected), |d, c| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w_full()
                        .h(px(2.))
                        .bg(rgb(c)),
                )
            })
            .into_any_element()
    }

    /// A quiet icon button of the pane head: 40px wide, a 12px rune, and a
    /// 28px rounded fill under the pointer. Hidden on an unfocused pane
    /// until the pointer is on its head.
    fn head_button(
        &self,
        session: &str,
        icon: &'static str,
        label: &'static str,
        focused: bool,
        act: HeadAct,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id = session.to_owned();
        let head = SharedString::from(format!("head:{session}"));
        let name = SharedString::from(format!("{icon}:{session}"));
        // What it does, without the key: the name a screen reader says.
        let key = crate::keys::label_of(match act {
            HeadAct::Maximize => "maximize",
            HeadAct::Focus => "focus-mode",
            HeadAct::Close => "close-pane",
        });
        let tip = if key.is_empty() {
            label.to_owned()
        } else {
            format!("{label} ({key})")
        };
        let button = self
            .icon_btn(name, icon, label, 14., (28., 28.))
            .w(px(40.))
            // The head's gap stops at the buttons.
            .ml(px(-10.))
            .h_full()
            .when(!focused, |d| {
                d.invisible().group_hover(head, |s| s.visible())
            });
        self.tip(button, tip)
            // A press on a button does not select text or start a drag in the pane.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                // The pane is focused first: the modes act on the focused pane.
                this.select(&id);
                this.current = Some(format!("session:{id}"));
                this.keys = Keys::Terminal;
                match act {
                    HeadAct::Maximize => this.toggle_maximize(),
                    HeadAct::Focus => this.toggle_focus_mode(),
                    HeadAct::Close => this.close_pane(&id),
                }
                window.focus(&this.focus, cx);
                cx.notify();
            }))
            .into_any_element()
    }

    /// The sessions of the view on screen: the shown group's, else the focused one.
    pub fn shown_ids(&self) -> Vec<String> {
        match self.shown_group() {
            Some(g) => g
                .layout
                .sessions()
                .into_iter()
                .filter(|id| self.find(id).is_some())
                .collect(),
            // The Skipper split shows two panes with no group.
            None => self
                .skipper_group_ids()
                .or_else(|| self.ledger_split_ids())
                .unwrap_or_else(|| self.active.iter().cloned().collect()),
        }
    }

    pub fn modes_on(&self) -> bool {
        self.focus_mode || self.maximized.is_some()
    }

    pub fn leave_modes(&mut self) {
        self.focus_mode = false;
        self.maximized = None;
    }

    /// `toggleFocusMode` of modes.ts. With one pane, focus mode is maximize.
    pub fn toggle_focus_mode(&mut self) {
        let shown = self.shown_ids();
        if shown.len() == 1 && !self.ledger_two_states() {
            return if self.modes_on() {
                self.leave_modes()
            } else {
                self.toggle_maximize()
            };
        }
        // From maximize, focus mode shows the view's panes again with the chrome still hidden.
        if self.maximized.take().is_some() {
            self.focus_mode = true;
        } else if self.modes_on() {
            self.leave_modes();
        } else if self.active.as_ref().is_some_and(|a| shown.contains(a)) {
            self.focus_mode = true;
            self.seen = shown;
        }
    }

    /// `toggleMaximize` of modes.ts: only the focused pane, the chrome hidden.
    pub fn toggle_maximize(&mut self) {
        let shown = self.shown_ids();
        let one = shown.len() == 1 && !self.ledger_two_states();
        if self.maximized.is_some() {
            if one {
                self.leave_modes();
            } else {
                self.maximized = None;
            }
            return;
        }
        let Some(active) = self.active.clone().filter(|a| shown.contains(a)) else {
            return;
        };
        if one && self.focus_mode {
            return self.leave_modes();
        }
        self.maximized = Some(active);
        self.seen = shown;
    }

    /// `settleModes`: a move away from the view ends the mode.
    fn settle_modes(&mut self) {
        let shown = self.shown_ids();
        if let Some(m) = &self.maximized
            && (self.active.as_ref() != Some(m) || !shown.contains(m))
        {
            self.maximized = None;
        }
        if self.focus_mode && !shown.iter().any(|id| self.seen.contains(id)) {
            self.focus_mode = false;
        }
        self.seen = shown;
    }

    /// The next or previous pane of the view, wrapping. Maximize moves with it.
    pub fn step_pane(&mut self, up: bool) {
        let ids = self.shown_ids();
        let Some(i) = self
            .active
            .as_ref()
            .and_then(|a| ids.iter().position(|x| x == a))
        else {
            return;
        };
        if ids.len() < 2 {
            return;
        }
        let next = ids[(i + if up { ids.len() - 1 } else { 1 }) % ids.len()].clone();
        if self.maximized.is_some() {
            self.maximized = Some(next.clone());
        }
        self.select(&next);
        self.current = Some(format!("session:{next}"));
        self.keys = Keys::Terminal;
    }

    /// `closePane`: take the session out of the group on screen. It keeps
    /// running and stays selected, alone.
    pub fn close_pane(&mut self, id: &str) {
        // The child of a Skipper split closes the split.
        if self.ledger_close_pane(id) {
            return;
        }
        let Some(g) = self.shown_group().cloned() else {
            return;
        };
        if !g.layout.sessions().iter().any(|s| s == id) {
            return;
        }
        // Observed in the desktop app: when the last session leaves, the group goes.
        // Its empty panes stay while a session is left.
        let rest = g
            .layout
            .without(id)
            .filter(|l| l.sessions().iter().any(|s| !skiff_core::group::is_slot(s)));
        match rest {
            Some(layout) => {
                let mut g = g;
                g.focus = layout
                    .sessions()
                    .into_iter()
                    .find(|s| !skiff_core::group::is_slot(s));
                g.layout = layout;
                if let Some(old) = self.connection.groups.iter_mut().find(|o| o.id == g.id) {
                    *old = g.clone();
                }
                self.send(Command::SaveGroup(g));
            }
            None => {
                self.connection.groups.retain(|o| o.id != g.id);
                self.send(Command::DeleteGroup(g.id));
            }
        }
        self.group = None;
        self.select(id);
        self.current = Some(format!("session:{id}"));
        self.keys = Keys::Terminal;
    }

    /// A standard button of the welcome page: an icon and a word in mono, on a faint fill.
    fn welcome_button(
        &self,
        id: impl Into<SharedString>,
        icon: Option<&'static str>,
        word: String,
    ) -> Button {
        let t = self.tokens;
        self.std_btn(id)
            .h(px(HEAD))
            .gap(px(8.))
            .px(px(20.))
            .font_family("JetBrains Mono")
            .text_size(px(13.))
            .children(icon.map(|kind| {
                svg()
                    .path(icons::path(kind))
                    .size(px(14.))
                    .flex_none()
                    .text_color(rgb(t.ink(icons::agent_color(kind))))
            }))
            .child(word)
    }

    /// `renderWelcome`: what the terminal area shows with no pane. First run:
    /// add a project, or start the Skiff agent. A project with nothing on
    /// screen: start an agent in its main worktree.
    fn welcome(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let title = |d: Div| d.text_size(px(22.)).font_weight(FontWeight::BOLD);
        let text = |d: Div| {
            d.max_w(px(420.))
                .text_size(px(14.))
                .line_height(px(21.))
                .text_color(rgb(t.text_3))
        };
        let no_agent = self
            .agents
            .as_ref()
            .is_some_and(|a| !a.iter().any(|a| a.enabled));
        let no_agent_line = || {
            div()
                .max_w(px(420.))
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(rgb(t.error))
                .child(i18n::tr("welcome.noAgent"))
        };
        let mut bx = div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(16.))
            .bg(self.pane_fill(t.bg_deep))
            .text_center();
        let project = self.current_project().map(|pi| &self.projects[pi]);
        let main = project.and_then(|p| {
            p.worktrees
                .iter()
                .find(|w| w.is_main)
                .or(p.worktrees.first())
        });
        if self.projects.is_empty() && !self.remote() {
            let add = self
                .main_btn("welcome-add")
                .h(px(HEAD))
                .px(px(20.))
                .text_size(px(14.))
                .child(i18n::tr("welcome.addProject"))
                .on_click(cx.listener(|this, e: &ClickEvent, _, cx| {
                    this.add_project_menu(e.position(), cx);
                    cx.notify();
                }));
            bx = bx
                .child(title(div()).child(i18n::tr("welcome.firstTitle")))
                .child(text(div()).child(
                    i18n::tr("welcome.firstText"),
                ));
            if no_agent {
                bx = bx.child(add).child(no_agent_line());
            } else {
                let kind = self
                    .admiral_choice()
                    .map_or("other", |a| icons::agent_id_kind(&a.id, &a.command));
                let agent = self
                    .welcome_button("welcome-agent", Some(kind), self.main_name.clone())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_crew(None);
                        cx.notify();
                    }));
                bx = bx.child(div().flex().child(add).child(agent)).child(
                    div()
                        .max_w(px(420.))
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(rgb(t.text_dim))
                        .child(i18n::arg("welcome.skiffAgentLine", "name", &self.main_name)),
                );
            }
        } else if let (Some(p), Some(w)) = (project, main) {
            let pc = self.project_color(Some(p));
            let name = div().text_color(rgb(pc)).child(p.name.clone());
            let ready = self.just_added.as_deref() == Some(p.name.as_str());
            let branch = w
                .branch
                .clone()
                .unwrap_or_else(|| crate::base_name(&w.path));
            let folder = p.kind == skiff_core::project::ProjectKind::Folder;
            bx = bx.child(
                title(div())
                    .flex()
                    .gap(px(6.))
                    .child(name)
                    .when(ready, |d| d.child(i18n::tr("welcome.ready").trim_start_matches("{name}").trim_start())),
            );
            let key = if folder { "welcome.startIn" } else { "welcome.startInRepo" };
            let (before, after) = i18n::tr(key).split_once("{branch}").unwrap_or_default();
            let end = after.chars().next().map_or(0, char::len_utf8);
            let (punctuation, rest) = after.split_at(end);
            let rest = rest.trim_start();
            bx = if no_agent {
                bx.child(no_agent_line())
            } else {
                bx.child(
                    text(div())
                        .flex()
                        .flex_wrap()
                        .justify_center()
                        .gap(px(4.))
                        .child(before.trim_end())
                        .child(
                            div()
                                .font_family("JetBrains Mono")
                                .child(format!("{branch}{punctuation}")),
                        )
                        .when(!rest.is_empty(), |d| d.child(rest)),
                )
            };
            let mut actions = div().flex().gap(px(8.));
            for (i, c) in self.launch_choices().into_iter().enumerate() {
                let (kind, word) = match c {
                    None => ("shell", i18n::tr("welcome.shell").to_owned()),
                    Some(a) => (icons::agent_id_kind(&a.id, &a.command), a.id.clone()),
                };
                let cwd = w.path.clone();
                actions = actions.child(
                    self.welcome_button(format!("welcome-start-{i}"), Some(kind), word)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let choice = this.launch_choices().get(i).map(|c| c.cloned());
                            if let Some(agent) = choice {
                                this.start(cwd.clone(), agent, None);
                            }
                            cx.notify();
                        })),
                );
            }
            bx = bx.child(actions);
        } else {
            bx = bx.child(text(div()).child(i18n::tr("welcome.noSession")));
        }
        bx.into_any_element()
    }

    /// `w` and `h`: the room the layout has, for the tiles of an empty pane.
    fn layout(
        &self,
        layout: &Layout,
        path: &str,
        at: Bounds<Pixels>,
        dock: Option<(String, f32, AnyElement)>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        // The child dock sits in the split at its path. The saved divider
        // ratio and the drag bounds of that split exclude the dock.
        let (dock, pass) = match dock {
            Some(d) if d.0 == path && matches!(layout, Layout::Split { .. }) => (Some(d), None),
            other => (None, other),
        };
        let at = match &dock {
            Some(d) => Bounds::new(
                at.origin,
                size(px((f32::from(at.size.width) - d.1).max(0.)), at.size.height),
            ),
            None => at,
        };
        // The dock is a column. A top/bottom child split shares the
        // remaining width, with both panes beside the dock.
        if matches!(
            layout,
            Layout::Split {
                dir: SplitDir::Col,
                ..
            }
        ) && let Some((_, _, grid)) = dock
        {
            return div()
                .size_full()
                .flex()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(self.layout(layout, path, at, None, cx)),
                )
                .child(grid)
                .into_any_element();
        }
        let (pass_a, pass_b) = match pass {
            Some(d) if d.0.starts_with(&format!("{path}a")) => (Some(d), None),
            other => (None, other),
        };
        let dock = dock.map(|d| d.2);
        let (w, h) = (f32::from(at.size.width), f32::from(at.size.height));
        match layout {
            Layout::Pane { session } => match self.find(session) {
                Some(i) => self.pane(i, cx),
                None if skiff_core::group::is_slot(session) => self.slot_pane(session, w, h, cx),
                None => div().size_full().bg(rgb(t.bg_deep)).into_any_element(),
            },
            Layout::Split { dir, ratio, a, b } => {
                let row = *dir == SplitDir::Row;
                let a_at = crate::drag::bisect(at, *dir, *ratio, false);
                let b_at = crate::drag::bisect(at, *dir, *ratio, true);
                let (aw, ah) = (f32::from(a_at.size.width), f32::from(a_at.size.height));
                let dragged = self.divider.as_ref().is_some_and(|d| d.0 == path);
                let grip = SharedString::from(format!("divider:{path}"));
                let own = path.to_owned();
                // Panes touch; one 1px rule between them. The divider takes no
                // room: 7px over the edge take the press, and a drag moves the edge.
                div()
                    .size_full()
                    .relative()
                    .flex()
                    .when(!row, |d| d.flex_col())
                    .child(
                        div()
                            .flex_none()
                            .when(row, |d| {
                                let d = if dock.is_some() {
                                    d.w(px(aw))
                                } else {
                                    d.w(relative(*ratio))
                                };
                                d.h_full().border_r_1()
                            })
                            .when(!row, |d| d.h(relative(*ratio)).w_full().border_b_1())
                            .border_color(rgb(if dragged { t.text_dim } else { t.rule }))
                            .child(self.layout(a, &format!("{path}a"), a_at, pass_a, cx)),
                    )
                    .children(dock)
                    .child(div().flex_1().min_w_0().min_h_0().child(self.layout(
                        b,
                        &format!("{path}b"),
                        b_at,
                        pass_b,
                        cx,
                    )))
                    .child(
                        div()
                            .id(grip)
                            .absolute()
                            .when(row, |d| {
                                d.left(px(aw - 4.))
                                    .top_0()
                                    .w(px(7.))
                                    .h_full()
                                    .cursor_col_resize()
                            })
                            .when(!row, |d| {
                                d.top(px(ah - 4.))
                                    .left_0()
                                    .h(px(7.))
                                    .w_full()
                                    .cursor_row_resize()
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.begin_region_resize(&own);
                                    this.divider = Some((own.clone(), at));
                                    cx.notify();
                                }),
                            ),
                    )
                    .into_any_element()
            }
        }
    }

    /// A divider drag: the split at the divider's path takes the pointer's
    /// place in its box as its ratio, kept in 0.1 to 0.9.
    fn drag_divider(&mut self, to: Point<Pixels>) {
        let Some((path, at)) = self.divider.clone() else {
            return;
        };
        // A Skipper group keeps its layout in this client.
        if self.skipper_group_divider(at, to) {
            return;
        }
        // The Skipper split keeps its own tree.
        if self.ledger_drag_divider(&path, at, to) {
            return;
        }
        let Some(gid) = self.group.clone() else {
            return;
        };
        let Some(g) = self.connection.groups.iter_mut().find(|g| g.id == gid) else {
            return;
        };
        resize_split(&mut g.layout, &path, at, to);
    }

    /// The divider drag ended: the group keeps its new shape.
    fn drop_divider(&mut self) {
        if self.divider.take().is_none() {
            return;
        }
        if self.skipper_group_drop() {
            return;
        }
        if let Some(g) = self.shown_group().cloned() {
            self.send(Command::SaveGroup(g));
        }
    }

    /// An empty pane of a group, as canvas.ts draws it: a head that says
    /// what it is, with × to drop it, and Shell and every enabled agent as a
    /// grid of flush tiles. Digits pick.
    fn slot_pane(&self, slot: &str, w: f32, h: f32, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let id = slot.to_owned();
        let pc = self.project_color(None);
        let head_group = SharedString::from(format!("head:{slot}"));
        let x_id = id.clone();
        // `.cell.focused`: the pane with the keys shows its button.
        let keys_here = self.keys == Keys::Slot(id.clone());
        let head = div()
            .id(head_group.clone())
            .group(head_group.clone())
            .flex_none()
            .h(px(HEAD))
            .flex()
            .items_center()
            .gap(px(10.))
            .pl(px(16.))
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(t.text_dim))
            .child(i18n::tr("pane.startSession"))
            .child(
                self.tip(
                    self.icon_btn(
                        format!("x:{slot}"),
                        "x",
                        i18n::tr("pane.remove"),
                        14.,
                        (28., 28.),
                    )
                    .w(px(40.))
                    .h_full()
                    .when(!keys_here, |d| {
                        d.invisible().group_hover(head_group, |s| s.visible())
                    }),
                    i18n::tr("pane.remove"),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.remove_slot(&x_id);
                    cx.notify();
                })),
            );
        let body = if let Some(name) = self.starting.get(slot) {
            div()
                .h(px(HEAD))
                .flex()
                .items_center()
                .px(px(16.))
                .text_size(px(12.))
                .text_color(rgb(t.text_3))
                .child(i18n::arg("pane.starting", "name", &name))
                .into_any_element()
        } else {
            let choices: Vec<(&'static str, String)> = self
                .launch_choices()
                .into_iter()
                .map(|c| match c {
                    None => ("shell", i18n::tr("welcome.shell").to_owned()),
                    Some(a) => (icons::agent_id_kind(&a.id, &a.command), a.id.clone()),
                })
                .collect();
            let commands: Vec<String> = self
                .launch_choices()
                .into_iter()
                .map(|c| c.map_or("$SHELL".to_owned(), |a| a.command.clone()))
                .collect();
            let longest = choices
                .iter()
                .map(|c| c.1.chars().count())
                .max()
                .unwrap_or(5);
            let fit = fit_slot(choices.len(), w, (h - HEAD).max(0.), longest as f32);
            let lit = (self.keys == Keys::Slot(id.clone())).then_some(self.slot_lit);
            let mut grid = div()
                .flex()
                .flex_col()
                .gap(px(1.))
                .bg(rgb(t.rule))
                .border_b_1()
                .border_color(rgb(t.rule));
            for r in 0..fit.rows {
                let mut line = div().flex().gap(px(1.)).h(px(fit.height));
                for c in 0..fit.cols {
                    let i = r * fit.cols + c;
                    let Some((kind, name)) = choices.get(i) else {
                        // The short last row: empty cells of the ground.
                        line = line.child(div().flex_1().bg(rgb(t.bg_deep)));
                        continue;
                    };
                    let tile_id = id.clone();
                    let on = lit == Some(i);
                    let glow = crate::theme::mix(t.bg_panel, pc, 0.22);
                    let key = if i < 9 {
                        (i + 1).to_string()
                    } else {
                        String::new()
                    };
                    let command = commands.get(i).cloned().unwrap_or_default();
                    let tile = Button::new(SharedString::from(format!("tile:{slot}:{i}")))
                        .focusable(false)
                        .accessibility_label(name.clone())
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .line_height(phi())
                        .when(!fit.short, |d| {
                            d.flex_col().justify_center().gap(px(8.)).px(px(8.))
                        })
                        .when(fit.short, |d| {
                            d.justify_start().gap(px(6.)).pl(px(22.)).pr(px(6.))
                        })
                        .cursor_pointer()
                        .bg(rgb(if on { glow } else { t.bg_panel }))
                        .when(on, |d| d.border_l_2().border_color(rgb(pc)))
                        .hover(|s| s.bg(rgb(glow)).border_l_2().border_color(rgb(pc)))
                        .text_color(rgb(t.text))
                        .child(
                            div()
                                .absolute()
                                .left(px(8.))
                                .when(!fit.short, |d| d.top(px(6.)))
                                .when(fit.short, |d| d.top(px(fit.height / 2. - 6.)))
                                .font_family("JetBrains Mono")
                                .text_size(px(11.))
                                .line_height(px(11.))
                                .text_color(rgb(t.text_dim))
                                .child(key),
                        )
                        .child(
                            svg()
                                .path(icons::path(kind))
                                .size(px(fit.icon))
                                .flex_none()
                                .text_color(rgb(t.ink(icons::agent_color(kind)))),
                        )
                        .child(
                            div()
                                .max_w_full()
                                .truncate()
                                .font_family("JetBrains Mono")
                                .text_size(px(if fit.short { 11. } else { 12. }))
                                .child(name.clone()),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.fill_slot(&tile_id, i);
                            cx.notify();
                        }));
                    // `canvas.ts`: the name, then the command line.
                    line = line.child(self.tip(tile, format!("{name}\n{command}")));
                }
                grid = grid.child(line);
            }
            grid.into_any_element()
        };
        let down = id.clone();
        let scroll = self
            .slot_scroll
            .borrow_mut()
            .entry(id.clone())
            .or_default()
            .clone();
        div()
            .id(SharedString::from(format!("slot-cell:{slot}")))
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(self.pane_fill(t.bg_deep))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.kbd = false;
                    this.slot_lit = 0;
                    this.keys = Keys::Slot(down.clone());
                    window.focus(&this.focus, cx);
                    cx.notify();
                }),
            )
            .child(head)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .child(
                        div()
                            .id(SharedString::from(format!("slot-body:{slot}")))
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&scroll)
                            .child(body),
                    )
                    // `.slot`: a thin scrollbar in the strong rule color.
                    .child(self.thin_scrollbar(&scroll)),
            )
            .into_any_element()
    }

    /// A key while an empty pane has the keys: digits pick, the arrows move
    /// over the tiles, Tab goes to the next empty pane, Delete drops the pane.
    pub fn slot_key(&mut self, slot: &str, key: &str, shift: bool, window: &Window) -> bool {
        let n = self.launch_choices().len();
        if n == 0 {
            return false;
        }
        let (w, h) = self.slot_room(slot, window);
        let longest = self
            .launch_choices()
            .iter()
            .map(|c| c.map_or(5, |a| a.id.chars().count()))
            .max()
            .unwrap_or(5);
        let cols = fit_slot(n, w, (h - HEAD).max(0.), longest as f32).cols;
        let i = self.slot_lit.min(n - 1);
        match key {
            k if k.len() == 1 && (b'1'..=b'9').contains(&k.as_bytes()[0]) => {
                let pick = (k.as_bytes()[0] - b'1') as usize;
                if pick < n {
                    self.fill_slot(slot, pick);
                }
            }
            "enter" | "space" => self.fill_slot(slot, i),
            "right" => self.slot_lit = (i + 1) % n,
            "left" => self.slot_lit = (i + n - 1) % n,
            // Up and Down keep the column. Down into the short last row lands on its last tile.
            "down" if (i / cols + 1) * cols < n => self.slot_lit = (i + cols).min(n - 1),
            "up" if i >= cols => self.slot_lit = i - cols,
            "up" | "down" => {}
            "tab" => {
                let slots: Vec<String> = self
                    .shown_group()
                    .map(|g| g.layout.sessions())
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|s| skiff_core::group::is_slot(s))
                    .collect();
                if let Some(at) = slots.iter().position(|s| s == slot) {
                    let next = (at + if shift { slots.len() - 1 } else { 1 }) % slots.len();
                    self.slot_lit = 0;
                    self.keys = Keys::Slot(slots[next].clone());
                }
            }
            "delete" => self.remove_slot(slot),
            _ => return false,
        }
        true
    }

    /// The room of a pane of the group on screen, from the window's size.
    fn slot_room(&self, slot: &str, window: &Window) -> (f32, f32) {
        let (w, h) = self.area_size(window);
        fn find(l: &Layout, id: &str, w: f32, h: f32) -> Option<(f32, f32)> {
            match l {
                Layout::Pane { session } => (session == id).then_some((w, h)),
                Layout::Split { dir, ratio, a, b } => {
                    let (aw, ah) = if *dir == SplitDir::Row {
                        ((w * *ratio as f32).round(), h)
                    } else {
                        (w, (h * *ratio as f32).round())
                    };
                    let (bw, bh) = if *dir == SplitDir::Row {
                        (w - aw, h)
                    } else {
                        (w, h - ah)
                    };
                    find(a, id, aw, ah).or_else(|| find(b, id, bw, bh))
                }
            }
        }
        self.shown_group()
            .and_then(|g| find(&g.layout, slot, w, h))
            .unwrap_or((w, h))
    }

    /// The room the panes have: the window without the chrome a mode hides.
    fn area_size(&self, window: &Window) -> (f32, f32) {
        let v = window.viewport_size();
        // The Ledger takes its room at the right of the panes.
        let (w, h) = (
            f32::from(v.width) - self.ledger_width(),
            f32::from(v.height),
        );
        // The window's own title bar stays in every mode.
        let h = h - self.title_h() - self.error_height(window);
        // The menu bar stays in every mode too.
        let h = h - self.menu_bar_height();
        if self.modes_on() {
            (w, h.max(0.))
        } else {
            ((w - 284.).max(0.), (h - 80.).max(0.))
        }
    }
}

/// The tile grid of an empty pane.
struct SlotFit {
    cols: usize,
    rows: usize,
    height: f32,
    short: bool,
    icon: f32,
}

/// `fitSlot` of canvas.ts: the columns for the pane's size. Every choice
/// shows without a scroll where it can, and a tile holds its name on one
/// line. Of the splits that fit, the one with the most nearly square tiles
/// and the fewest empty cells wins. `longest`: the longest name, in characters.
fn fit_slot(n: usize, w: f32, h: f32, longest: f32) -> SlotFit {
    const TILE_MAX: f32 = 150.;
    const TILE_FULL: f32 = 80.;
    const TILE_SHORT: f32 = 40.;
    // JetBrains Mono: 0.6em a character, at 11px in a short tile and 12px in a full one.
    let short_w = longest * 6.6 + 51.;
    let full_w = longest * 7.2 + 17.;
    let mut best: Option<(SlotFit, f32)> = None;
    for cols in 1..=n.max(1) {
        let rows = n.div_ceil(cols);
        let tile_w = (w - (cols as f32 - 1.)) / cols as f32;
        let tile_h = ((h - rows as f32) / rows as f32).min(TILE_MAX).floor();
        let short = tile_h < TILE_FULL;
        if tile_h < TILE_SHORT || tile_w < if short { short_w } else { full_w } {
            continue;
        }
        let cost = (tile_w / tile_h / 1.25).ln().abs()
            + (rows * cols - n) as f32 / n as f32
            + if short { 2. } else { 0. };
        if best.as_ref().is_none_or(|b| cost < b.1) {
            let icon = if short {
                16.
            } else {
                (tile_h * 0.3).clamp(20., 36.).round()
            };
            best = Some((
                SlotFit {
                    cols,
                    rows,
                    height: tile_h,
                    short,
                    icon,
                },
                cost,
            ));
        }
    }
    best.map(|b| b.0).unwrap_or_else(|| {
        // Nothing fits: short tiles, as many columns as hold a name, and the pane scrolls.
        let cols = (((w + 1.) / (short_w + 1.)).floor() as usize).clamp(1, n.max(1));
        SlotFit {
            cols,
            rows: n.div_ceil(cols),
            height: TILE_SHORT,
            short: true,
            icon: 16.,
        }
    })
}

/// `progressOf` of programStatus.ts: the program's progress while it works.
fn progress_of(s: &skiff_core::session::SessionInfo) -> Option<u8> {
    let p = s.program_status.as_ref()?;
    (s.state == SessionState::Working && !p.stalled)
        .then_some(p.progress)
        .flatten()
}

/// What a pane head button runs.
#[derive(Clone, Copy)]
enum HeadAct {
    Maximize,
    Focus,
    Close,
}

/// `statusNote` of programStatus.ts: what the program's own report (OSC
/// 7501) adds to the state. `None` when it adds nothing.
pub(crate) fn status_note(s: &skiff_core::session::SessionInfo) -> Option<String> {
    let p = s.program_status.as_ref()?;
    let what = match (s.state, p.state.as_str()) {
        (SessionState::Waiting, "blocked") => match p.kind.as_deref() {
            Some("permission") => i18n::tr("status.permission"),
            Some("question") => i18n::tr("status.question"),
            Some("auth") => i18n::tr("status.auth"),
            _ => "",
        },
        (SessionState::Idle, "done") if s.unread => i18n::tr("status.done"),
        (SessionState::Idle, "error") if s.unread => i18n::tr("status.failed"),
        (SessionState::Working, _) if p.stalled => i18n::tr("status.stalled"),
        _ => "",
    };
    let what = match (s.state, p.progress) {
        (SessionState::Working, Some(n)) if what.is_empty() && !p.stalled => i18n::arg("status.progress", "n", &n),
        _ => what.to_owned(),
    };
    // A message says more only while the program waits or after its turn.
    let msg = if s.state != SessionState::Working && p.state != "idle" {
        p.msg.clone().unwrap_or_default()
    } else {
        String::new()
    };
    let note = match (what.is_empty(), msg.is_empty()) {
        (false, false) => i18n::fill(i18n::tr("status.withMsg"), &[("what", &what), ("msg", &msg)]),
        (false, true) => what,
        _ => msg,
    };
    (!note.is_empty()).then_some(note)
}

/// A folder as the menu shows it: `~` for the home folder, and its tail when long.
pub(crate) fn short_path(p: &std::path::Path) -> String {
    let mut s = p.display().to_string();
    if let Some(home) = dirs::home_dir().map(|h| h.display().to_string())
        && let Some(rest) = s.strip_prefix(&home)
    {
        s = format!("~{rest}");
    }
    let chars: Vec<char> = s.chars().collect();
    if chars.len() > 24 {
        format!("…{}", chars[chars.len() - 23..].iter().collect::<String>())
    } else {
        s
    }
}

fn num(n: usize, color: u32) -> impl IntoElement {
    div()
        .font_family("JetBrains Mono")
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(12.))
        .text_color(rgb(color))
        .child(n.to_string())
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.latency.sidebar_render(self.skippers_view);
        self.sync_pins();
        if !self.skippers_view || self.modes_on() || self.mission.open || self.settings.is_some() {
            self.clear_skipper_press();
        }
        self.restore_initial_place();
        self.inputs_sync(window, cx);
        self.sliders_sync(window, cx);
        self.tips_begin(cx);
        // The room the panes and the Ledger share: the window without the side panel.
        let side = if self.modes_on() { 0. } else { 284. };
        self.ledger
            .room
            .set(f32::from(window.viewport_size().width) - side);
        self.ledger_settle(cx);
        let (local, total) = self.session_counts();
        self.mission_settle(window, cx);
        self.settle_modes();
        self.settle_theme();
        self.glass_settle(window, cx);
        self.sync_preview(cx);
        self.sync_terminals(window, cx);
        self.workspace_sync();
        self.save_place();
        self.window_settle(window);
        self.bar_settle();
        self.system_menu_sync(cx);
        self.peek_save();
        let t = self.tokens;
        let chrome = !self.modes_on();
        self.settle_sidebar(chrome, cx);
        let area = self.terminal_area(window, cx);
        let ledger = self.ledger_panel(window, cx);
        let covered = self.settings.is_some() && self.glass_level() > 0;
        // Only canvases that reach paint register panes, including Ledger splits.
        // Peek replaces the area and uses its own canvas.
        self.visible_grids.clear();
        if !covered && let Some(i) = self.shown_tool() {
            self.visible_grids
                .push((self.hosts.generation, self.tools[i].info.id.clone()));
        }
        // The menu bar stays in focus mode and maximize, as the desktop app's does.
        let bar = self.menu_bar_height() > 0.;
        let info = self.info_view(window, cx);
        let ctx = self.ctx_view(window, cx);
        let bar_menu = self.bar_view(chrome, cx);
        let title_bar = self.title_bar(window, cx);
        let edges = self.resize_edges(window, cx);
        let confirm = self.confirm_view(cx);
        let prompt = self.prompt_view(window, cx);
        let theme_pick = self.theme_pick_view(window, cx);
        let avatar = self.avatar_view(window, cx);
        let palette = self.palette_view(window, cx);
        let images = self.images_view(window, cx);
        let find = self.find_view(window, cx);
        let settings = self.settings_view(window, cx);
        let mission = self.mission_view(window, cx);
        // Typed text comes through the platform's input handler, for the
        // terminal and for a field, also with no pane on screen.
        let view = cx.entity();
        let typed = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                window.handle_input(
                    &view.read(cx).focus,
                    ElementInputHandler::new(bounds, view.clone()),
                    cx,
                );
            },
        )
        .absolute()
        .size_0();
        crate::native_menu::system_handlers(div(), cx)
            // The window has the focus for the tree and the terminal. With a
            // node of its own, the current tree row can report that focus.
            .id("window")
            .role(gpui::Role::Group)
            .size_full()
            .relative()
            .child(typed)
            // A press away from the row in rename ends the rename with its name.
            .capture_any_mouse_down(cx.listener(|this, e: &MouseDownEvent, window, cx| {
                this.tips.hide(cx);
                this.clear_sheet_stop(cx);
                this.input_press_away(e.position, window, cx);
            }))
            // A key takes the tooltip away, as a press does. The key goes on to its owner.
            .capture_key_down(cx.listener(|this, _, _, cx| this.tips.hide(cx)))
            .flex()
            .flex_col()
            .when(self.glass_level() == 0, |d| d.bg(rgb(t.bg_deep)))
            .children(self.ground_el())
            .text_color(rgb(t.text))
            .text_size(px(13.))
            .font_family("Inter")
            .track_focus(&self.focus)
            .key_context(crate::input::CONTEXT)
            .on_action(cx.listener(|this, _: &crate::input::TabKey, window, cx| {
                this.tab_key(false, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &crate::input::TabBackKey, window, cx| {
                    this.tab_key(true, window, cx)
                }),
            )
            .on_key_down(cx.listener(Self::dispatched_key))
            .on_modifiers_changed(cx.listener(|this, _, _, cx| {
                if this.skippers_view { cx.notify(); }
            }))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| {
                if this.clear_skipper_press() { cx.notify(); }
            }))
            .capture_any_mouse_up(cx.listener(|this, e: &MouseUpEvent, _, cx| {
                if e.button == MouseButton::Left && this.release_skipper(e.position, cx) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if this.move_skipper_pointer(e) {
                    return cx.notify();
                }
                if e.dragging() && this.color_drag > 0 {
                    this.color_drag_to(e.position);
                    return cx.notify();
                }
                if e.dragging() && this.divider.is_some() {
                    this.drag_divider(e.position);
                    return cx.notify();
                }
                if let Some((route, id, button)) = this.mouse_capture.clone() {
                    if e.pressed_button == Some(button) {
                        this.report_mouse(
                            route,
                            &id,
                            e.position,
                            e.modifiers,
                            32 + u8::from(button == MouseButton::Middle),
                            false,
                        );
                        return;
                    }
                    this.mouse_capture = None;
                }
                if e.dragging()
                    && let Some(id) = this.dragging.clone()
                    && let Some(s) = this.pointer_screen(&id)
                {
                    let (p, side) = s.hit(e.position);
                    if let Some(selection) = &mut s.term.selection {
                        let previous = selection.clone();
                        selection.update(p, side);
                        if *selection == previous {
                            return;
                        }
                        #[cfg(target_os = "linux")]
                        s.publish_selection(cx);
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::release_mouse))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release_mouse))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.dragging = None;
                    this.color_drag = 0;
                    if this.divider.is_some() {
                        this.drop_divider();
                        cx.notify();
                    }
                }),
            )
            .children(title_bar)
            .when(bar, |d| d.child(self.menu_bar(cx)))
            // Focus mode and maximize hide the top bar; Mission control brings it back.
            .when(chrome || self.mission.open, |d| {
                d.child(self.top_bar(total, window, cx))
            })
            .children(self.error_band(cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    // Building visible rows also updates navigation and Peek targets.
                    // Terminal damage alone cannot prove that these are unchanged.
                    .when(chrome && !covered, |d| {
                        d.child(self.render_tree(window, cx))
                    })
                    .when(!covered, |d| {
                        d.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .relative()
                                .overflow_hidden()
                                .when(self.glass_level() == 0, |d| d.bg(rgb(t.bg_deep)))
                                // The project's image: one picture behind every pane.
                                .children(self.backdrop().map(|(file, _)| {
                                    img(file)
                                        .absolute()
                                        .size_full()
                                        .object_fit(gpui::ObjectFit::Cover)
                                }))
                                .child(
                                    div()
                                        .relative()
                                        .size_full()
                                        .map(|d| self.session_target(d, crate::drag::Target::Area, cx))
                                        .child(area)
                                        .children(self.zoom_badge(None))
                                        .children(find),
                                ),
                        )
                        // The Ledger, at the right of a Skipper's pane.
                        .children(ledger)
                    })
                    // Settings covers the side panel and the terminal.
                    .children(settings)
                    // Mission control covers them too, under the top bar.
                    .children(mission),
            )
            .when(chrome, |d| d.child(self.status_bar(local, window, cx)))
            // The color picker of Custom color… is over Avatar….
            .children(avatar)
            .children(prompt)
            .children(theme_pick)
            .children(self.hosts_scrim(cx))
            .when(ctx.is_some(), |d| {
                d.child(
                    div()
                        .id("ctx-scrim")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_any_mouse_down(cx.listener(|this, _, _, cx| {
                            this.ctx = None;
                            cx.notify();
                        })),
                )
            })
            .children(ctx)
            .children(images)
            .children(bar_menu)
            .children(palette)
            .children(info)
            .children(confirm)
            .children(self.daemon_overlay(window, cx))
            .children(edges)
            .child(self.tips_layer())
            .children(self.skipper_ghost())
            .children(self.latency.sidebar_paint_marker())
    }
}
