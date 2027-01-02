use crate::i18n;
use super::{Check, Page, Phase, store};
use crate::{
    Workspace, icons,
    edge::Edge,
    ui::{Act, Confirm, Entry, item},
};
use gpui::{prelude::*, *};

#[derive(Clone, PartialEq)]
pub enum HostAction {
    Check,
    Clipboard(bool),
    Allow,
    Disconnect,
    Manage,
}

impl Workspace {
    pub fn render_tree(&mut self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.tokens;
        let mut list = div()
            .id("sidebar-scroll")
            .track_scroll(&self.tree_scroll)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let ids = self.endpoints();
        let multi = ids.len() > 1;
        self.hosts.navigation.clear();
        let mods = window.modifiers();
        self.hosts.skippers.numbers = mods.shift && if cfg!(target_os = "macos") { mods.platform } else { mods.control };
        let measure = self.latency.measuring_sidebar();
        let start = measure.then(std::time::Instant::now);
        let pins = self.pinned_section(cx);
        let mut build = start.map(|at| at.elapsed());
        if pins.is_some() && !multi {
            list = list.mt(px(16.));
        }
        for id in ids {
            let route = self.host_route(&id);
            let folded = multi && self.hosts.folded.contains(&id);
            let mut section = div()
                .id(SharedString::from(format!("host:{id:?}:{route:?}")))
                .flex()
                .flex_col()
                .flex_none();
            if multi {
                section = section.child(self.host_head(&id, folded, cx));
            }
            if !folded {
                if let Some(route) = route {
                    let tree = self.with_host(route, |view| {
                        view.ledger_start(cx);
                        if view.hosts.background {
                            view.sidebar_ledger();
                        }
                        // A parked pane keeps its selection but paints no highlight.
                        let saved = view
                            .hosts
                            .background
                            .then(|| (view.current.take(), view.active.take()));
                        let start = measure.then(std::time::Instant::now);
                        let tree = view.host_tree(window, cx);
                        if let (Some(total), Some(start)) = (&mut build, start) {
                            *total += start.elapsed();
                        }
                        if let Some((current, active)) = saved {
                            view.current = current;
                            view.active = active;
                        }
                        // The tree keeps its visible rows in order through a disconnect.
                        if !view.hosts.down || !view.skippers_view {
                            // A second row of one pane gets no stop of its own.
                            let mut seen = std::collections::HashSet::new();
                            view.hosts.navigation.extend(
                                view.rows.borrow().iter()
                                    .filter(|key| seen.insert(key.as_str()))
                                    .map(|key| (route, key.clone())),
                            );
                        }
                        tree.when(view.hosts.down, |d| d.opacity(0.45))
                            .capture_any_mouse_down(cx.listener(move |view, _, _, cx| {
                                if !view.focus_route(route) {
                                    cx.stop_propagation();
                                }
                                cx.notify();
                            }))
                            .capture_any_mouse_up(cx.listener(move |view, _, _, cx| {
                                if view.hosts.generation != route || view.hosts.down {
                                    cx.stop_propagation();
                                }
                            }))
                    });
                    section = section.children(tree);
                } else {
                    section = section.child(
                        div()
                            .px(px(16.))
                            .py(px(10.))
                            .text_size(px(12.))
                            .text_color(rgb(t.text_3))
                            .child(i18n::arg("sidebar.waitingFor", "host", &self.host_label(id.as_deref()))),
                    );
                }
            }
            list = list.child(section);
        }
        // Only the foreground Host marks a row current. A frame with no
        // Skipper selected leaves that Host's previous scope intact.
        if self.skippers_view && let Some(pin) = self.hosts.skippers.current_pin() {
            self.last_skipper = Some(pin);
        }
        if let Some(build) = build {
            self.latency.sidebar_rows(build);
        }
        div()
            .id("sidebar")
            .w(px(self.side_width()))
            .flex_none()
            .relative()
            .h_full()
            .flex()
            .flex_col()
            .bg(self.panel(t.item))
            .border_r_1()
            .border_color(rgb(t.rule))
            .child(self.view_tabs(cx))
            .child(div().flex().flex_col().flex_1().min_h_0().children(pins).child(list))
            .children(self.selection_bar(cx))
            .child(self.edge_handle(Edge::Side, cx))
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<Edge>, window, cx| {
                this.drag_edge(Edge::Side, e, window, cx)
            }))
    }

    fn host_head(
        &mut self,
        id: &Option<String>,
        folded: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let name = self.host_label(id.as_deref());
        let status = self.hosts.attempts.get(id).map(|a| match a.phase {
            Phase::Failed => i18n::tr("hosts.needsAttention").to_owned(),
            Phase::Connecting => i18n::arg("connect.connecting", "host", &name),
        });
        let counts = if folded && status.is_none() {
            self.host_route(id)
                .and_then(|route| self.with_host(route, |view| view.rollup(None)))
        } else {
            None
        };
        let fold = id.clone();
        let menu = id.clone();
        let menu_label = i18n::arg("sidebar.menu", "name", &name);
        let open = self.ctx.as_ref().is_some_and(|ctx| {
            matches!(ctx.entries.first(), Some(Entry::Item(item))
                if matches!(&item.act, Act::Host(target, _, _) if target == id))
        });
        let bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
        let anchor = bounds.clone();
        let group = SharedString::from(format!("host-head:{id:?}"));
        div()
            .group(group.clone())
            .flex()
            .items_center()
            .flex_none()
            .gap(px(8.))
            .font_weight(FontWeight::SEMIBOLD)
            .h(px(40.))
            .bg(rgb(t.bg_raised))
            .border_y_1()
            .border_color(rgb(t.rule_strong))
            .text_color(rgb(t.text))
            .text_size(px(13.))
            .child(
                gpui::base::Button::new("host-fold")
                    .focusable(false)
                    .accessibility_label(name.clone())
                    .aria_expanded(!folded)
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .cursor_pointer()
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
                            .truncate()
                            .min_w_0()
                            .when(status.is_some(), |d| d.text_color(rgb(t.text_dim)))
                            .child(name),
                    )
                    .children(status.map(|s| {
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(t.text_3))
                            .truncate()
                            .child(s)
                    }))
                    .children(counts)
                    .child(
                        div()
                            .flex_none()
                            .w(px(9.))
                            .when(!folded && !open, |d| {
                                d.invisible().group_hover(group.clone(), |d| d.visible())
                            })
                            .child(if folded { "▸" } else { "▾" }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.hosts.folded.remove(&fold) {
                            this.hosts.folded.insert(fold.clone());
                        }
                        cx.notify();
                    })),
            )
            .child(
                gpui::base::Button::new("host-more")
                    .focusable(false)
                    .accessibility_label(menu_label)
                    .flex_none()
                    .w(px(38.))
                    .h_full()
                    .flex()
                    .items_center()
                    .px(px(12.))
                    .cursor_pointer()
                    .relative()
                    .child(
                        canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {})
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full(),
                    )
                    .when(!open, |d| d.invisible().group_hover(group, |d| d.visible()))
                    .child("⋯")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.section_menu(menu.clone(), anchor.get().bottom_left());
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    pub(crate) fn picker_fault(&self) -> bool {
        self.remote() && self.error.is_some() && self.connection.picker_fault == self.error
    }

    pub(crate) fn picker_needs_update(&self) -> bool {
        self.picker_fault()
            && self.connection.data.as_ref().is_some_and(|c| {
                !c.is_closed()
                    && (c
                        .hello()
                        .require(&skiff_host_api::Capability::folders())
                        .is_err()
                        || c.hello()
                            .require(&skiff_host_api::Capability::project_config())
                            .is_err())
            })
    }

    pub(crate) fn check_picker_host(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.hosts.shown.clone() {
            let reinstall = self.picker_needs_update();
            self.connection.picker_fault = None;
            self.error = None;
            if reinstall {
                self.hosts_manage(Page::List, cx);
                self.host_check_update(id, true, cx);
            } else {
                self.hosts_manage(Page::Check(Check::new(id)), cx);
            }
        }
    }

    pub(super) fn menu_generation(&self, id: &Option<String>) -> Option<u64> {
        self.hosts
            .attempts
            .get(id)
            .map(|a| a.n)
            .or_else(|| self.host_route(id))
    }

    fn section_menu(&mut self, id: Option<String>, at: Point<Pixels>) {
        let Some(n) = self.menu_generation(&id) else {
            return;
        };
        let name = self.host_label(id.as_deref());
        let mut entries = Vec::new();
        let mut add = |label: &str, action, disabled| {
            let mut row = item("", label, None, Act::Host(id.clone(), n, action));
            row.icon = None;
            row.disabled = disabled;
            entries.push(Entry::Item(row));
        };
        if let Some(endpoint) = &id {
            add(&i18n::arg("hosts.checkHost", "name", &name), HostAction::Check, false);
            if self.hosts.up(Some(endpoint)) {
                let connection = if self.hosts.shown == id {
                    &self.connection
                } else {
                    &self.hosts.parked[&id].connection
                };
                let allowed = connection.identity.as_ref().is_some_and(|live| {
                    self.hosts
                        .find(endpoint)
                        .is_some_and(|h| h.clipboard_for(live))
                });
                add(
                    if allowed {
                        i18n::tr("hosts.clipboardBlock")
                    } else {
                        i18n::tr("hosts.clipboardAllow")
                    },
                    HostAction::Clipboard(!allowed),
                    false,
                );
            }
        }
        add(
            i18n::tr("hosts.disconnect"),
            HostAction::Disconnect,
            !self.can_disconnect(&id),
        );
        add(i18n::tr("hosts.manage"), HostAction::Manage, false);
        self.open_ctx(name, entries, at, self.tokens.working);
    }

    pub fn host_action(
        &mut self,
        id: Option<String>,
        n: u64,
        action: HostAction,
        cx: &mut Context<Self>,
    ) {
        if self.menu_generation(&id) != Some(n) {
            return;
        }
        match action {
            HostAction::Manage => self.hosts_manage(Page::List, cx),
            HostAction::Check => {
                if let Some(id) = id {
                    self.hosts_manage(Page::Check(Check::new(id)), cx)
                }
            }
            HostAction::Disconnect => self.host_disconnect(id, cx),
            HostAction::Clipboard(true) if id.is_some() && self.focus_route(n) => {
                self.confirm = Some(Confirm {
                    title: i18n::arg("hosts.clipboardTitle", "name", &self.shown_host_name()),
                    body: i18n::tr("hosts.clipboardBody").into(),
                    action: i18n::tr("hosts.clipboardAction").into(),
                    act: Act::Host(id, n, HostAction::Allow),
                });
            }
            HostAction::Allow | HostAction::Clipboard(false) => {
                let Some(endpoint) = id else {
                    return;
                };
                if !self.focus_route(n) {
                    return;
                }
                let Some(live) = self.connection.identity.clone() else {
                    return;
                };
                let result = store::update(&self.hosts.file, |hosts| {
                    let h = hosts
                        .hosts
                        .iter_mut()
                        .find(|h| h.id == endpoint && h.host_id.as_deref() == Some(live.as_str()))
                        .ok_or_else(|| anyhow::anyhow!(i18n::tr("gpui.identityChanged")))?;
                    h.clipboard_host =
                        (action == HostAction::Allow).then(|| live.as_str().to_owned());
                    Ok(())
                });
                if let Err(e) = result {
                    self.error = Some(e.to_string());
                }
                self.hosts_reload(cx);
            }
            _ => {}
        }
    }
}
