//! The Host cell of the top bar and the Hosts panel under it, as
//! `app/hostsPanel.ts` and `styles/connect.css` draw them: one row for this
//! computer and one for each known Host, with its state and one action, the
//! lines of a try while it connects or after it failed, then Add SSH Host…
//! and Manage Hosts….
use crate::i18n;
use std::time::{Duration, Instant};

use gpui::{
    Anchor, AnyElement, ClickEvent, ClipboardItem, Context, FontWeight, InteractiveElement,
    IntoElement, MouseButton, ParentElement, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Window,
    base::{Button, FocusTrapElement, Popover},
    div, phi,
    prelude::FluentBuilder,
    px, rgb, svg,
};

use super::{Page, Phase};
use crate::{Workspace, icons, settings::Tab};

thread_local! {
    /// The scroll of the Hosts panel's list, under the Kit's scrollbar.
    static PANEL_SCROLL: ScrollHandle = ScrollHandle::new();
}

/// What a Host's row offers.
#[derive(Clone, Copy, PartialEq)]
enum RowAct {
    Connect,
    Cancel,
    Disconnect,
}

impl Workspace {
    /// Opens or closes the panel. While it is open with a try in it, the
    /// times in it follow the clock.
    fn set_hosts_panel(&mut self, open: bool, cx: &mut Context<Self>) {
        if open == self.hosts.panel {
            return;
        }
        if !open {
            self.close_hosts_panel();
        } else {
            self.hosts.panel = true;
            self.ctx = None;
            self.hosts.panel_timer = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let tick = this.update(cx, |view, cx| {
                        if view.hosts.attempts.values().any(|a| {
                            a.phase == Phase::Connecting || a.next.is_some()
                        }) {
                            cx.notify();
                        }
                    });
                    if tick.is_err() {
                        break;
                    }
                }
            }));
        }
        cx.notify();
    }

    fn close_hosts_panel(&mut self) {
        self.hosts.panel = false;
        self.hosts.panel_timer = None;
    }

    /// Escape closes the open panel. True: the key was the panel's.
    pub fn hosts_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if !self.hosts.panel || key != "escape" {
            return false;
        }
        self.close_hosts_panel();
        cx.notify();
        true
    }

    /// Settings › Hosts from the panel: the list, the Add form, or a Host's check list.
    pub(super) fn hosts_manage(&mut self, page: Page, cx: &mut Context<Self>) {
        self.close_hosts_panel();
        self.open_settings_at(Tab::Hosts, cx);
        match page {
            Page::List => self.hosts.page = Page::List,
            Page::Form(_) => self.host_form_open(None, cx),
            Page::Check(c) => self.host_check(c.id, cx),
        }
        cx.notify();
    }

    /// Keep keyboard focus on the trigger or in the open panel. A connection
    /// change can replace the focused action while the panel stays open.
    pub(crate) fn hosts_focus_sync(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.hosts.panel {
            return self
                .hosts
                .cell_focus
                .get()
                .is_some_and(|cell| cell.is_focused(window));
        }
        if let Some(panel) = self.hosts.panel_focus.get()
            && panel.is_rendered(window)
            && !panel.contains_focused(window, cx)
        {
            panel.focus(window, cx);
        }
        true
    }

    /// `.host-cell`: the Host this window shows. A dot shows only while its
    /// link is down. A press opens the Hosts panel under it.
    pub fn host_cell(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let remote = self.remote();
        let down = self.hosts.down;
        let name = self.shown_host_name();
        let open = self.hosts.panel;
        let cell = self.hosts.cell_focus.get_or_init(|| cx.focus_handle());
        let trigger = Button::new("host-cell")
            .track_focus(cell)
            .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" {
                    window.focus(&this.focus, cx);
                    cx.stop_propagation();
                }
            }))
            .aria_expanded(open)
            // Keep the opener focused until PopoverState captures its return handle.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .focus_visible(|s| s.bg(t.hover()))
            .accessibility_label(SharedString::from(format!(
                "{} · {name}",
                i18n::tr("settings.tab.hosts")
            )))
            .h_full()
            .min_w_0()
            .relative()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(16.))
            .line_height(phi())
            .text_size(px(12.))
            .text_color(rgb(t.text_3))
            .cursor_pointer()
            .hover(|s| s.bg(t.hover()))
            .when(self.hosts.panel, |d| d.bg(t.hover()))
            .when(down, |d| {
                d.child(div().size(px(8.)).flex_none().bg(rgb(t.error)))
            })
            .child(
                svg()
                    .path(icons::path(if remote { "host-remote" } else { "host" }))
                    .size(px(14.))
                    .flex_none()
                    .text_color(rgb(t.text_3)),
            )
            .child(
                div()
                    .min_w_0()
                    .max_w(px(200.))
                    .truncate()
                    .when(remote && !down, |d| {
                        d.text_color(rgb(t.text)).font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(down, |d| d.text_color(rgb(t.text_dim)))
                    .child(name),
            )
            // Popover handles mouse down. A second toggle on release would close it.
            .on_click(cx.listener(move |this, event, _, cx| {
                if !matches!(event, ClickEvent::Mouse(_)) {
                    this.set_hosts_panel(!open, cx);
                }
            }));
        let focus = self.hosts.panel_focus.get_or_init(|| cx.focus_handle());
        let panel = open.then(|| self.hosts_panel(focus, cx));
        Popover::new("hosts-popover")
            .h_full()
            .min_w_0()
            .anchor(Anchor::TopRight)
            .offset(px(4.))
            .open(open)
            .track_focus(focus)
            .trigger(trigger)
            .on_open_change(cx.listener(|this, open: &bool, _, cx| this.set_hosts_panel(*open, cx)))
            .content(move |_, _, _| div().children(panel))
            .into_any_element()
    }

    /// Block clicks through to the workspace. Popover owns outside dismissal.
    pub fn hosts_scrim(&self, _: &Context<Self>) -> Option<AnyElement> {
        self.hosts.panel.then(|| {
            div()
                .id("hosts-scrim")
                .absolute()
                .inset_0()
                .occlude()
                .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
                .into_any_element()
        })
    }

    /// `.hp-foot` and the buttons of a failed try: words on the panel, a faint fill under the pointer.
    fn hp_btn(&self, id: impl Into<SharedString>, words: &str) -> Button {
        let t = self.tokens;
        let id: SharedString = id.into();
        Button::new(id)
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .px(px(16.))
            .line_height(phi())
            .text_size(px(13.))
            .text_color(rgb(t.text))
            .cursor_pointer()
            .hover(|s| s.bg(t.hover()))
            .focus_visible(|s| s.bg(t.hover()))
            .styles(|s| s.disabled(|s| s.opacity(0.45)))
            .child(words.to_owned())
    }

    /// `.hosts-panel`.
    fn hosts_panel(&self, focus: &gpui::FocusHandle, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let ids = std::iter::once(None).chain(self.hosts.known.iter().map(|h| Some(h.id.clone())));
        let rows: Vec<AnyElement> = ids.map(|id| self.hp_host(id, cx)).collect();
        let scroll = PANEL_SCROLL.with(ScrollHandle::clone);
        let list = div()
            .id("hp-list")
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&scroll);
        div()
            .focus_trap("hosts-panel", focus)
            .role(gpui::Role::Group)
            .aria_label(i18n::tr("settings.tab.hosts"))
            .w(px(420.))
            .max_h(px(560.))
            .occlude()
            .cursor_default()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(8.))
            .bg(rgb(t.bg_raised))
            .border_1()
            .border_color(rgb(t.rule))
            .shadow_lg()
            .text_size(px(13.))
            .text_color(rgb(t.text))
            .font_weight(FontWeight::NORMAL)
            // A press in the panel is the panel's: the cell under it stays as it is.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .relative()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                        list.child(
                            div()
                                .h(px(40.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .pl(px(16.))
                                .border_b_1()
                                .border_color(rgb(t.rule))
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(t.text_3))
                                .child(i18n::tr("settings.tab.hosts")),
                        )
                        .children(rows)
                        .child(
                            self.hp_btn("hp-add", i18n::tr("hosts.addSsh"))
                                .w_full()
                                .justify_start()
                                .border_b_1()
                                .border_color(rgb(t.rule))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.hosts_manage(Page::Form(super::Form::new(None)), cx);
                                })),
                        )
                        .child(
                            self.hp_btn("hp-manage", i18n::tr("hosts.manage"))
                                .w_full()
                                .justify_start()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.hosts_manage(Page::List, cx);
                                })),
                        ),
                    )
                    .child(self.overlay_scrollbar(&scroll)),
            )
            .into_any_element()
    }

    /// `.hp-host`: one Host's row, then the lines of its try.
    fn hp_host(&self, id: Option<String>, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let key = id.clone().unwrap_or_default();
        let label = self.host_label(id.as_deref());
        let attempt = self.hosts.attempt_to(id.as_deref());
        let up = self.hosts.up(id.as_deref());
        let lost = self.hosts.shown == id && self.hosts.down;
        let (square, state, bad) = match attempt.map(|a| a.phase) {
            Some(Phase::Connecting) => (t.text_3, i18n::arg("connect.connecting", "host", &label), false),
            Some(Phase::Failed) => (t.error, i18n::tr("hosts.needsAttention").to_owned(), true),
            None if up => (t.working, i18n::tr("hosts.connected").to_owned(), false),
            None if lost => (t.error, i18n::tr("hosts.needsAttention").to_owned(), true),
            None => (t.text_3, i18n::tr("hosts.disconnected").to_owned(), false),
        };
        let act = match (attempt.is_some(), up) {
            (true, _) => RowAct::Cancel,
            (false, true) => RowAct::Disconnect,
            (false, false) => RowAct::Connect,
        };
        let off = match act {
            RowAct::Disconnect | RowAct::Cancel => !self.can_disconnect(&id),
            RowAct::Connect => false,
        };
        let words = match act {
            RowAct::Connect => i18n::tr("hosts.connect"),
            RowAct::Cancel => i18n::tr("dialog.cancel"),
            RowAct::Disconnect => i18n::tr("hosts.disconnect"),
        };
        let pick = id.clone();
        // A successful handshake must not turn a pending Cancel click into Disconnect.
        let generation = self.menu_generation(&id);
        let row = div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(16.))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(div().size(px(6.)).flex_none().bg(rgb(square)))
            .child(
                svg()
                    .path(icons::path(if id.is_some() {
                        "host-remote"
                    } else {
                        "host"
                    }))
                    .size(px(14.))
                    .flex_none()
                    .text_color(rgb(t.text_3)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(!up && attempt.is_none(), |d| d.text_color(rgb(t.text_3)))
                    .child(label.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .max_w(px(180.))
                    .truncate()
                    .text_size(px(12.))
                    .text_color(rgb(if bad { t.error_text } else { t.text_3 }))
                    .child(state),
            )
            .child(
                self.hp_btn(
                    SharedString::from(format!("hp-act:{key}:{words}:{generation:?}")),
                    words,
                )
                .w(px(108.))
                .h_full()
                .justify_center()
                .px(px(12.))
                .disabled(off)
                .when(!off, |b| {
                    b.on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if this.menu_generation(&pick) != generation
                            || this.hosts.up(pick.as_deref()) != up
                        {
                            return;
                        }
                        match act {
                            RowAct::Connect => this.host_pick(pick.clone(), cx),
                            RowAct::Cancel | RowAct::Disconnect => {
                                this.host_disconnect(pick.clone(), cx)
                            }
                        }
                    }))
                }),
            );
        let Some(a) = attempt else {
            return div().flex_none().child(row).into_any_element();
        };
        let attempt_id = a.n;
        let failed = a.phase == Phase::Failed;
        // While it connects, the last lines. After it failed, all of them.
        let from = if failed {
            0
        } else {
            a.lines.len().saturating_sub(8)
        };
        let lines = div()
            .flex_none()
            .py(px(4.))
            .pl(px(50.))
            .pr(px(12.))
            .bg(rgb(t.bg_deep))
            .font_family("JetBrains Mono")
            .text_size(px(12.))
            .line_height(px(20.))
            .children(
                a.lines[from..]
                    .iter()
                    .map(|line| div().w_full().child(line.clone())),
            );
        let now = Instant::now();
        let time = match (failed, a.next) {
            (true, Some(next)) => i18n::arg("connect.nextTry", "n", next.saturating_duration_since(now).as_secs_f32().ceil() as u64),
            (true, None) => String::new(),
            (false, _) => format!("{} s", a.since.elapsed().as_secs()),
        };
        let quiet = || {
            div()
                .flex_none()
                .min_h(px(28.))
                .flex()
                .items_center()
                .pl(px(50.))
                .pr(px(12.))
                .bg(rgb(t.bg_panel))
                .text_size(px(12.))
        };
        let copy = a.lines.join("\n");
        let check = id.clone();
        let accept = id.clone().filter(|_| a.received.is_some());
        let changed = accept.is_some();
        let acts = div()
            .flex_none()
            .flex()
            .pl(px(34.))
            .bg(rgb(t.bg_panel))
            .border_t_1()
            .border_color(rgb(t.rule))
            .when_some(check, |d, host| {
                d.child(
                    self.hp_btn(SharedString::from(format!("hp-check:{key}")), i18n::tr("connect.check"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if this
                                .hosts
                                .attempt_to(Some(&host))
                                .is_some_and(|a| a.n == attempt_id)
                            {
                                this.hosts_manage(Page::Check(super::Check::new(host.clone())), cx);
                            }
                        })),
                )
            })
            // A Host with another identity is tried again once the person accepts it.
            .when(!changed, |d| {
                d.child(
                    self.hp_btn(SharedString::from(format!("hp-again:{key}")), i18n::tr("connect.tryAgain"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.host_retry(attempt_id, cx);
                        })),
                )
            })
            .when_some(accept, |d, host| {
                d.child(
                    self.hp_btn(
                        SharedString::from(format!("hp-accept:{key}")),
                        i18n::tr("gpui.acceptIdentity"),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if this
                            .hosts
                            .attempt_to(Some(&host))
                            .is_some_and(|a| a.n == attempt_id)
                        {
                            this.host_ask_identity(&host, cx);
                        }
                    })),
                )
            })
            .child(
                self.hp_btn(SharedString::from(format!("hp-copy:{key}")), i18n::tr("hosts.copyOutput"))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                    })),
            );
        div()
            .flex_none()
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(row)
            .child(lines)
            .when(failed, |d| {
                d.child(
                    quiet()
                        .text_color(rgb(t.error))
                        .child(i18n::arg("connect.cannot", "host", &label)),
                )
            })
            .when(!time.is_empty(), |d| {
                d.child(quiet().text_color(rgb(t.text_3)).child(time))
            })
            .when(failed, |d| d.child(acts))
            .into_any_element()
    }

    /// The confirm before a Host's new identity becomes the one it must report.
    pub fn host_ask_identity(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(a) = self.hosts.attempt_to(Some(id)) else {
            return;
        };
        if a.received.is_none() || a.tried.as_ref() != self.hosts.find(id) {
            return;
        }
        let token = format!("{}/{id}", a.n);
        let name = self.host_label(Some(id));
        self.close_hosts_panel();
        // The confirm's action is a pick of Settings › Hosts.
        self.open_settings_at(Tab::Hosts, cx);
        self.hosts.page = Page::List;
        self.confirm = Some(crate::ui::Confirm {
            title: i18n::arg("hosts.identityTitle", "name", &name),
            body: i18n::tr("hosts.identityBody").into(),
            action: i18n::tr("hosts.identityAction").into(),
            act: crate::ui::Act::Pick("set.hosts.accept".into(), token),
        });
        cx.notify();
    }
}
