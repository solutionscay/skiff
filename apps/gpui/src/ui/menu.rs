//! One menu for every list of actions: a row's menu, a pane's, a picker's
//! list, and the flyouts beside them, as `ui/menu.ts` does them. GPUI Kit's `Positioner` places each one inside the window.
//!
//! The keys are with one menu at a time. A flyout that the pointer opened
//! shows, and the keys stay with the menu under it until the pointer or a key
//! goes into the flyout.
use std::{
    cell::{Cell, OnceCell},
    rc::Rc,
    time::Duration,
};

use gpui::{
    Anchor, AnyElement, Bounds, BoxShadow, ClickEvent, Context, Div, ElementId, FocusHandle,
    FontWeight, InteractiveElement, IntoElement, MouseMoveEvent, ParentElement, Pixels, Point,
    Role, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement, Styled, Task, Window,
    base::{Button, Positioner},
    canvas, deferred, div, phi, point,
    prelude::FluentBuilder,
    px, rgb, svg,
};

use super::{Act, CtxMenu, Entry, Item};
use crate::{Workspace, icons, tree::rgba_of};

/// A menu's width, and a flyout's.
const WIDE: f32 = 320.;
const FLY_WIDE: f32 = 280.;
/// The heights of a menu's title, an item, a section head and a rule.
const TITLE: f32 = 32.;
const ROW: f32 = 40.;
const HEAD: f32 = 28.;
const RULE: f32 = 1.;
/// A menu keeps this far from the window's edge.
const EDGE: f32 = 8.;
/// The pointer rests this long on an item before its flyout opens.
const REST: Duration = Duration::from_millis(120);

/// What an open menu keeps between frames.
#[derive(Default)]
pub(crate) struct State {
    /// Delete or Backspace on a project returns the keys to the pane on Escape.
    pub(super) terminal_on_escape: bool,
    /// Only the worktree launch menu draws its presets inline.
    pub(crate) launch_layouts: Option<Vec<skiff_core::group::Layout>>,
    focus: OnceCell<FocusHandle>,
    scroll: ScrollHandle,
    /// Where the menu shows, after the window's edges moved it.
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Where the pointer was at the last frame. A move event at the same
    /// place is no move: a menu drawn under a still pointer keeps its lit item.
    pointer: Cell<Option<Point<Pixels>>>,
    /// The lit item that the list last brought into sight.
    shown: Cell<Option<usize>>,
    /// The pointer opened this flyout: the keys are with the menu under it.
    held: bool,
    /// Opens the lit item's flyout after the pointer rests on it.
    timer: Option<Task<()>>,
}

impl CtxMenu {
    /// Where the menu shows: its place on screen, else where it was asked for.
    pub(super) fn place(&self) -> Point<Pixels> {
        self.state.bounds.get().map_or(self.at, |b| b.origin)
    }

    /// The menu again, for a flyout to stand beside. It keeps the scroll and the place.
    pub(super) fn copy(&self) -> CtxMenu {
        CtxMenu {
            title: self.title.clone(),
            entries: self.entries.clone(),
            at: self.at,
            lit: self.lit,
            pc: self.pc,
            filter: self.filter,
            query: self.query.clone(),
            parent: self.parent.as_ref().map(|p| Box::new(p.copy())),
            state: State {
                terminal_on_escape: self.state.terminal_on_escape,
                launch_layouts: self.state.launch_layouts.clone(),
                focus: self.state.focus.clone(),
                scroll: self.state.scroll.clone(),
                bounds: self.state.bounds.clone(),
                shown: self.state.shown.clone(),
                ..State::default()
            },
        }
    }

    fn item(&self, n: usize) -> Option<&Item> {
        match self.entries.get(n) {
            Some(Entry::Item(i)) => Some(i),
            _ => None,
        }
    }

    /// The first item a key can reach.
    fn first(&self) -> usize {
        self.live().first().copied().unwrap_or(0)
    }

    fn high(&self, e: &Entry) -> f32 {
        match e {
            Entry::Sep => RULE,
            Entry::Head(_) => HEAD,
            Entry::Item(i) if self.shows(i) => ROW,
            Entry::Item(_) => 0.,
        }
    }

    /// The entries that show before entry `n`: how many, and how high.
    fn before(&self, n: usize) -> (usize, f32) {
        self.entries
            .iter()
            .take(n)
            .map(|e| self.high(e))
            .filter(|h| *h > 0.)
            .fold((0, 0.), |(count, high), h| (count + 1, high + h))
    }

    /// The menu `depth` flyouts under this one.
    fn under(&self, depth: usize) -> Option<&CtxMenu> {
        let mut menu = self;
        for _ in 0..depth {
            menu = menu.parent.as_deref()?;
        }
        Some(menu)
    }

    /// The pointer opened this flyout, and the keys are still with the menu under it.
    fn held(&self) -> bool {
        self.state.held && self.parent.is_some()
    }

    /// Where a flyout of this menu opens: right of the lit item, in line with
    /// its top edge. Left of the menu when a window `wide` has no room.
    fn beside(&self, wide: f32) -> Option<Point<Pixels>> {
        let b = self.state.bounds.get()?;
        let title = if self.parent.is_none() { TITLE } else { 0. };
        let top = b.top() + px(1. + title + self.before(self.lit).1) + self.state.scroll.offset().y;
        let left = if f32::from(b.right()) + FLY_WIDE + EDGE <= wide {
            b.right() - px(1.)
        } else {
            (b.left() - px(FLY_WIDE - 1.)).max(px(0.))
        };
        Some(point(left, top))
    }

    /// Match the displayed chord, including Alt and any keymap override.
    fn hint(&self, hint: &str) -> Option<Act> {
        self.entries.iter().find_map(|e| match e {
            Entry::Item(i) if !i.disabled && self.shows(i) && i.key.is_some() && i.hint == hint => {
                Some(i.act.clone())
            }
            _ => None,
        })
    }
}

impl Workspace {
    /// Deferred menus have no focused ancestor in the accessibility tree.
    /// Give the level that handles keys its own focus without changing the selection.
    pub(crate) fn menu_focus(&self, cx: &Context<Self>) -> Option<&FocusHandle> {
        if let Some(bar) = &self.bar {
            return Some(&bar.focus);
        }
        let menu = self.ctx.as_ref()?;
        let owner = menu.under(usize::from(menu.held()))?;
        Some(owner.state.focus.get_or_init(|| cx.focus_handle()))
    }

    /// Only buttons contribute child nodes. Each level names its active button,
    /// but only the focused level reports that button as keyboard focus.
    pub(crate) fn menu_surface(
        panel: Stateful<Div>,
        role: Role,
        focus: Option<&FocusHandle>,
        active: Option<usize>,
    ) -> Stateful<Div> {
        panel
            .role(role)
            .when_some(focus, |d, focus| {
                d.track_focus(focus)
                    .on_action(|_: &crate::input::TabKey, _, _| {})
                    .on_action(|_: &crate::input::TabBackKey, _, _| {})
            })
            .when_some(active, |d, index| {
                d.a11y_synthetic_children(move |builder| {
                    let menu = builder.parent_node();
                    if let Some(&item) = menu.children().get(index) {
                        menu.set_active_descendant(item);
                    }
                })
            })
    }

    /// The menu bar handles mouse presses and drag releases separately. AccessKit's
    /// default Click synthesizes both at the item's center, which can be
    /// clipped or covered. Dispatch it directly to the requested button.
    pub(crate) fn menu_activation(
        button: Button,
        handle_mouse_click: bool,
        cx: &Context<Self>,
        activate: impl Fn(&mut Self, bool, &mut Window, &mut Context<Self>) + 'static,
    ) -> Button {
        let activate = Rc::new(cx.listener(move |this, keys: &bool, window, cx| {
            activate(this, *keys, window, cx);
        }));
        let accessible = activate.clone();
        button
            .on_a11y_action(gpui::AccessibleAction::Click, move |_, window, cx| {
                accessible(&true, window, cx);
            })
            .on_click(move |event, window, cx| {
                if handle_mouse_click || !matches!(event, ClickEvent::Mouse(_)) {
                    activate(&matches!(event, ClickEvent::Keyboard(_)), window, cx);
                }
            })
    }

    /// The menu handles keys. Its buttons leave keyboard focus on the list.
    pub(crate) fn menu_item_button(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        disabled: bool,
    ) -> Button {
        Button::new(id)
            .focusable(false)
            .accessibility_label(label)
            .role(Role::MenuItem)
            .disabled(disabled)
            .line_height(phi())
            .justify_start()
            .when(disabled, |d| d.opacity(0.4))
    }

    /// Closes `levels` flyouts. The menu under them has the keys.
    fn menu_pop(&mut self, levels: usize) {
        for _ in 0..levels {
            let Some(mut menu) = self.ctx.take() else {
                return;
            };
            match menu.parent.take() {
                Some(parent) => self.ctx = Some(*parent),
                None => {
                    self.ctx = Some(menu);
                    break;
                }
            }
        }
        if let Some(menu) = &mut self.ctx {
            menu.state.held = false;
            menu.state.timer = None;
        }
    }

    /// Opens the flyout of item `n` of the menu with the keys. `keys`: the
    /// flyout takes them, with its first item lit. Else the pointer opened it.
    fn menu_fly(&mut self, n: usize, keys: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = &mut self.ctx else { return };
        // The timer's own task can call this: it ends after the call.
        let _timer = menu.state.timer.take();
        let Some(act) = menu
            .item(n)
            .filter(|i| !i.disabled && i.act.flyout())
            .map(|i| i.act.clone())
        else {
            return;
        };
        menu.lit = n;
        self.run(act, window, cx);
        if let Some(fly) = &mut self.ctx
            && fly.parent.is_some()
        {
            fly.state.held = !keys;
        }
    }

    /// The pointer rests on item `n`: its flyout opens after `REST`.
    fn menu_rest(n: usize, window: &Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.ctx.as_ref().is_some_and(|m| m.lit == n && !m.held()) {
                    this.menu_fly(n, false, window, cx);
                    cx.notify();
                }
            });
        })
    }

    /// The pointer moved over item `n` of the menu `depth` flyouts under the
    /// one on top. The item takes the keys, so one item is lit whether the
    /// pointer or the arrows moved last.
    fn menu_pointer(
        &mut self,
        depth: usize,
        n: usize,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(top) = &self.ctx else { return };
        if top.state.pointer.get() == Some(at) {
            return;
        }
        top.state.pointer.set(Some(at));
        let Some((disabled, fly, lit)) = top
            .under(depth)
            .and_then(|m| Some((m.item(n)?, m.lit)))
            .map(|(i, lit)| (i.disabled, i.act.flyout(), lit))
        else {
            return;
        };
        if depth > 0 && lit == n {
            // Back on the item whose flyout shows: the flyout stays, and the keys are here.
            self.menu_pop(depth - 1);
            if let Some(fly) = &mut self.ctx {
                fly.state.held = true;
                fly.state.pointer.set(Some(at));
            }
            return cx.notify();
        }
        if depth == 0 && disabled {
            if let Some(menu) = &mut self.ctx {
                menu.state.timer = None;
            }
            return;
        }
        if depth == 0 && lit == n && !top.held() && (!fly || top.state.timer.is_some()) {
            return;
        }
        // Another item of a menu under a flyout: the flyout closes.
        self.menu_pop(depth);
        let Some(menu) = &mut self.ctx else { return };
        menu.state.pointer.set(Some(at));
        menu.state.held = false;
        if !disabled {
            menu.lit = n;
            // The item is under the pointer: the list does not scroll to it.
            menu.state.shown.set(Some(n));
            menu.state.timer = fly.then(|| Self::menu_rest(n, window, cx));
        }
        cx.notify();
    }

    /// A click on item `n` of the menu `depth` flyouts under the one on top.
    fn menu_click(
        &mut self,
        depth: usize,
        n: usize,
        keys: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.ctx.as_ref().and_then(|top| top.under(depth)) else {
            return;
        };
        let Some((act, fly)) = menu
            .item(n)
            .filter(|i| !i.disabled && menu.shows(i))
            .map(|i| (i.act.clone(), i.act.flyout()))
        else {
            return;
        };
        self.menu_pop(depth);
        let Some(menu) = &mut self.ctx else { return };
        menu.lit = n;
        if fly {
            self.menu_fly(n, keys, window, cx);
        } else {
            let launch = matches!(
                act,
                Act::StartAt(..) | Act::StartCwd(..) | Act::SplitStart(..) | Act::GroupStart(..)
            );
            self.run(act, window, cx);
            if launch && self.ctx.is_none() {
                // GPUI hit-tests the last drawn frame. Retire the menu scrim
                // after this click finishes, before the next press can hit it.
                window.defer(cx, |window, cx| window.draw(cx).clear(cx));
            }
        }
    }

    pub fn ctx_key(
        &mut self,
        key: &str,
        hint: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = &mut self.ctx else { return };
        // The pointer opened this flyout: the keys are with the menu under it.
        if menu.held() {
            match key {
                // Into the flyout: its first item.
                "right" | "enter" | "space" => {
                    menu.state.held = false;
                    menu.lit = menu.first();
                    return;
                }
                "escape" => {
                    self.ctx = None;
                    return;
                }
                "left" => return,
                _ => {
                    // An item of the flyout shows its key there. The key works from here too.
                    let own = menu.parent.as_ref().and_then(|p| p.hint(hint));
                    if own.is_none()
                        && let Some(act) = menu.hint(hint)
                    {
                        return self.run(act, window, cx);
                    }
                    self.menu_pop(1);
                }
            }
        }
        let Some(menu) = &mut self.ctx else { return };
        menu.state.timer = None;
        let live = menu.live();
        let at = live.iter().position(|i| *i == menu.lit);
        if key == "backspace" && menu.filter && !menu.query.is_empty() {
            menu.query.pop();
            menu.lit = menu.first();
            return;
        }
        // A key that an item shows picks that item. Enter always picks the lit one.
        let by_hint = menu.hint(hint);
        let lit = menu
            .item(menu.lit)
            .filter(|i| !i.disabled && menu.shows(i))
            .map(|i| (i.act.clone(), i.act.flyout()));
        let fly = menu.parent.is_some();
        let n = menu.lit;
        match key {
            "escape" | "left" if fly => self.menu_pop(1),
            "escape" => {
                let terminal = menu.state.terminal_on_escape;
                self.ctx = None;
                if terminal && self.active_index().is_some() && !self.peek_on() {
                    self.keys = crate::Keys::Terminal;
                }
            }
            "right" => {
                if let Some((_, true)) = lit {
                    self.menu_fly(n, true, window, cx);
                }
            }
            "down" if !live.is_empty() => menu.lit = live[at.map_or(0, |i| (i + 1) % live.len())],
            "up" if !live.is_empty() => {
                menu.lit = live[at.map_or(live.len() - 1, |i| (i + live.len() - 1) % live.len())]
            }
            "enter" | "space" => match lit {
                Some((_, true)) => self.menu_fly(n, true, window, cx),
                Some((act, false)) => self.run(act, window, cx),
                None => {}
            },
            _ => {
                if let Some(act) = by_hint {
                    self.run(act, window, cx);
                }
            }
        }
    }

    pub fn ctx_view(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let menu = self.ctx.as_ref()?;
        menu.state.pointer.set(Some(window.mouse_position()));
        // The menu with the keys, then the menus under its flyouts.
        let mut chain = vec![menu];
        while let Some(parent) = chain[chain.len() - 1].parent.as_deref() {
            chain.push(parent);
        }
        let levels = chain.len();
        let panels: Vec<AnyElement> = chain
            .iter()
            .enumerate()
            .rev()
            .map(|(depth, m)| self.ctx_panel(m, depth, levels - 1 - depth, window, cx))
            .collect();
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .children(panels)
                .into_any_element(),
        )
    }

    /// One menu. `depth`: how many flyouts are open over it; the menu at 0 is
    /// the one on top. `level`: how many menus are under it.
    fn ctx_panel(
        &self,
        menu: &CtxMenu,
        depth: usize,
        level: usize,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let pc = menu.pc;
        let view = window.viewport_size();
        let fly = menu.parent.as_deref();
        let launch = menu.state.launch_layouts.is_some();
        let edge = if launch { 0. } else { EDGE };
        // A flyout stands beside the lit item of its menu, and has no title.
        let (wide, at) = match fly {
            Some(parent) => (
                FLY_WIDE,
                parent.beside(f32::from(view.width)).unwrap_or(menu.at),
            ),
            // A menu stays where it opened: a filter that makes it shorter does not move it.
            None if launch => (280., menu.place()),
            None => (WIDE, menu.place()),
        };
        // The item the keys moved to comes into sight.
        if menu.state.shown.replace(Some(menu.lit)) != Some(menu.lit) {
            menu.state.scroll.scroll_to_item(menu.before(menu.lit).0);
        }
        let owns_keys = self
            .ctx
            .as_ref()
            .is_some_and(|top| depth == usize::from(top.held()));
        let focus = owns_keys.then(|| menu.state.focus.get_or_init(|| cx.focus_handle()));
        let active = menu
            .item(menu.lit)
            .filter(|i| !i.disabled && menu.shows(i) && !(depth == 0 && menu.held()))
            .map(|_| {
                menu.entries[..menu.lit]
                    .iter()
                    .filter(|e| matches!(e, Entry::Item(i) if menu.shows(i)))
                    .count()
            });
        let list = Self::menu_surface(div().id(("ctx-menu", level)), Role::Menu, focus, active)
            .aria_label(menu.title.clone())
            // The window's input handler only receives text while it owns focus.
            // Register the same handler for a focused, filterable menu.
            .when_some(focus.filter(|_| menu.filter), |d, focus| {
                let focus = focus.clone();
                let view = cx.entity();
                d.child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, cx| {
                            window.handle_input(
                                &focus,
                                gpui::ElementInputHandler::new(bounds, view.clone()),
                                cx,
                            );
                        },
                    )
                    .absolute()
                    .size_0(),
                )
            })
            .w(px(wide))
            .flex()
            .flex_col()
            .rounded(px(8.))
            .overflow_hidden()
            .bg(rgb(t.bg_panel))
            .border_1()
            .border_color(rgb(t.rule_strong))
            // `box-shadow: 0 12px 32px rgba(0, 0, 0, 0.5)`.
            .shadow(vec![BoxShadow {
                color: rgba_of(0, 0.5),
                offset: point(px(0.), px(12.)),
                blur_radius: px(32.),
                spread_radius: px(0.),
                inset: false,
            }])
            .occlude()
            .when(fly.is_none(), |d| {
                d.child(
                    div()
                        .h(px(TITLE))
                        .flex_none()
                        .flex()
                        .items_center()
                        .px(px(16.))
                        .border_b_1()
                        .border_color(rgb(t.rule))
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(t.text_3))
                        .truncate()
                        .child(if menu.query.is_empty() {
                            menu.title.clone()
                        } else {
                            format!("{}: {}", menu.title, menu.query)
                        }),
                )
            });
        // A long list scrolls inside the window.
        let title = if fly.is_none() { TITLE } else { 0. };
        let room = (f32::from(view.height) - 2. * edge - 2. - title).max(ROW);
        let mut body = div()
            .id(("ctx-body", level))
            .flex()
            .flex_col()
            .max_h(px(room))
            .track_scroll(&menu.state.scroll)
            .overflow_y_scroll();
        let mut after_item = false;
        for (n, entry) in menu.entries.iter().enumerate() {
            match entry {
                Entry::Sep => {
                    body = body.child(div().h(px(RULE)).flex_none().bg(rgb(t.rule)));
                }
                Entry::Head(words) => {
                    body = body.child(
                        div()
                            .h(px(HEAD))
                            .flex_none()
                            .flex()
                            .items_center()
                            .px(px(16.))
                            .bg(rgb(t.bg))
                            .border_b_1()
                            .when(after_item, |d| d.border_t_1())
                            .border_color(rgb(t.rule))
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(t.text_dim))
                            .child(words.clone()),
                    );
                    after_item = false;
                }
                Entry::Item(i) if !menu.shows(i) => {}
                Entry::Item(i) => {
                    after_item = true;
                    // One item is lit: the one with the keys, and the item whose flyout shows.
                    let lit = n == menu.lit && !i.disabled && !(depth == 0 && menu.held());
                    let settings = launch && matches!(i.act, Act::Settings);
                    let layout = match &i.act {
                        Act::NewGroup(_, _, index) => menu
                            .state
                            .launch_layouts
                            .as_ref()
                            .and_then(|layouts| layouts.get(*index)),
                        _ => None,
                    };
                    let ink = if settings {
                        t.working
                    } else if i.danger {
                        t.error_text
                    } else {
                        t.text
                    };
                    let bar = if i.danger { t.error_text } else { pc };
                    let icon_ink = if i.glyph {
                        t.ink(icons::agent_color(i.icon.unwrap_or("other")))
                    } else if i.danger {
                        t.error_text
                    } else if lit {
                        t.text_2
                    } else {
                        t.text_dim
                    };
                    let flyout = i.act.flyout();
                    let id = SharedString::from(format!("ctx-item-{level}-{n}"));
                    body = body.child(
                        Self::menu_item_button(id, i.label.clone(), i.disabled)
                            .when(lit && owns_keys, |d| d.aria_active_descendant())
                            .when(flyout, |d| d.aria_expanded(depth > 0 && n == menu.lit))
                            .h(px(ROW))
                            .flex_none()
                            .gap(px(12.))
                            .px(px(16.))
                            .text_color(rgb(ink))
                            .when(settings && !lit, |d| d.bg(rgb(t.bg)))
                            .when(!i.disabled, |d| d.cursor_pointer())
                            .when(lit, |d| {
                                d.bg(rgba_of(bar, if i.danger { 0.12 } else { 0.22 }))
                                    .border_l_2()
                                    .border_color(rgb(bar))
                                    .pl(px(14.))
                            })
                            .when(launch, |d| {
                                d.child(
                                    div()
                                        .w(px(10.))
                                        .flex_none()
                                        .text_size(px(11.))
                                        .text_color(rgb(t.text_dim))
                                        .child(i.hint.clone()),
                                )
                            })
                            .when_some(layout, |d, layout| {
                                d.child(crate::tree::layout_glyph(layout, t.text_2, 18., 13.))
                            })
                            .children((!settings && layout.is_none()).then(|| {
                                div()
                                    .w(px(14.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when_some(self.menu_lead(&i.act), |d, face| d.child(face))
                                    .children(i.icon.map(|name| {
                                        svg()
                                            .path(icons::path(name))
                                            .size(px(14.))
                                            .text_color(rgb(icon_ink))
                                            .when(i.flip, |s| {
                                                s.with_transformation(gpui::Transformation::scale(
                                                    gpui::size(-1., 1.),
                                                ))
                                            })
                                    }))
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(if launch && !settings { 14. } else { 13. }))
                                    .child(i.label.clone()),
                            )
                            .children((!launch).then(|| {
                                div()
                                    .flex_none()
                                    .max_w(px(180.))
                                    .truncate()
                                    .font_family("JetBrains Mono")
                                    .text_size(px(11.))
                                    .text_color(rgb(t.text_dim))
                                    .child(i.hint.clone())
                            }))
                            .when(flyout, |d| {
                                d.child(
                                    svg()
                                        .path(icons::path("chevron"))
                                        .size(px(14.))
                                        .flex_none()
                                        .text_color(rgb(t.text_dim))
                                        .with_transformation(gpui::Transformation::rotate(
                                            gpui::radians(-std::f32::consts::FRAC_PI_2),
                                        )),
                                )
                            })
                            .on_mouse_move(cx.listener(
                                move |this, e: &MouseMoveEvent, window, cx| {
                                    this.menu_pointer(depth, n, e.position, window, cx);
                                },
                            ))
                            .when(!i.disabled, |d| {
                                Self::menu_activation(d, true, cx, move |this, keys, window, cx| {
                                    this.menu_click(depth, n, keys, window, cx);
                                    cx.notify();
                                })
                            }),
                    );
                }
            }
        }
        let bounds = menu.state.bounds.clone();
        deferred(
            Positioner::corner(Anchor::TopLeft, at)
                .margin(px(edge))
                .on_position(move |place| bounds.set(Some(place.bounds)))
                .child(
                    list.child(
                        // `overflow-y: auto`: the list scrolls under the overlay scrollbar.
                        div()
                            .relative()
                            .child(body)
                            .child(self.overlay_scrollbar(&menu.state.scroll)),
                    ),
                ),
        )
        // A flyout is over its menu.
        .with_priority(2 + level)
        .into_any_element()
    }
}
