//! The window's own title bar and resize edges, for a system that draws
//! none: GNOME on Wayland gives a window no title bar, no buttons and no
//! edges. With a system title bar (X11, KDE, macOS) nothing here shows, so
//! a window never has two. The bar does what the desktop app's does: drag to
//! move, double-click to maximize, right-click for the window menu, and
//! minimize, maximize and close in the system's order.
use gpui::{
    AnyElement, ClickEvent, Context, CursorStyle, Decorations, Div, FontWeight, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, ParentElement, ResizeEdge, Stateful,
    StatefulInteractiveElement, Styled, Window, WindowButton, deferred, div,
    prelude::FluentBuilder, px, rgb, svg,
};

use crate::{Workspace, icons};

/// The height of the title bar.
pub const TITLE_H: f32 = 38.;
/// How far in from the window's edge a press resizes it, and how far along a corner.
const EDGE: f32 = 5.;
const CORNER: f32 = 16.;

/// The buttons left and right of the title, as the system orders them.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn button_sides(cx: &gpui::App) -> ([Option<WindowButton>; 3], [Option<WindowButton>; 3]) {
    let layout = cx
        .button_layout()
        .unwrap_or_else(gpui::WindowButtonLayout::linux_default);
    (layout.left, layout.right)
}

#[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
fn button_sides(_: &gpui::App) -> ([Option<WindowButton>; 3], [Option<WindowButton>; 3]) {
    (
        [None; 3],
        [
            Some(WindowButton::Minimize),
            Some(WindowButton::Maximize),
            Some(WindowButton::Close),
        ],
    )
}

impl Workspace {
    /// Reads who draws the window's frame. Call at the start of a render.
    pub fn window_settle(&mut self, window: &Window) {
        self.csd = match window.window_decorations() {
            Decorations::Client { tiling } if !window.is_fullscreen() => Some(tiling),
            _ => None,
        };
    }

    /// The height the title bar takes from the window. 0: the system draws it.
    pub fn title_h(&self) -> f32 {
        if self.csd.is_some() { TITLE_H } else { 0. }
    }

    /// The header bar's buttons are in the title bar: search and the main menu.
    pub fn header_in_title(&self) -> bool {
        self.csd.is_some() && self.menu_now != "menu-bar"
    }

    /// One of minimize, maximize and close.
    fn window_button(
        &self,
        which: WindowButton,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let t = self.tokens;
        let can = window.window_controls();
        let ink = rgb(t.text_2);
        let glyph = match which {
            WindowButton::Minimize if can.minimize => div()
                .w(px(10.))
                .h(px(1.))
                .mt(px(6.))
                .bg(ink)
                .into_any_element(),
            WindowButton::Maximize if can.maximize && window.is_maximized() => div()
                .size(px(11.))
                .relative()
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .right_0()
                        .size(px(8.))
                        .border_1()
                        .border_color(ink),
                )
                .child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .size(px(8.))
                        .border_1()
                        .border_color(ink)
                        .bg(self.panel(t.frame)),
                )
                .into_any_element(),
            WindowButton::Maximize if can.maximize => div()
                .size(px(9.))
                .border_1()
                .border_color(ink)
                .into_any_element(),
            WindowButton::Close => svg()
                .path(icons::path("x"))
                .size(px(14.))
                .text_color(ink)
                .into_any_element(),
            _ => return None,
        };
        let tip = match which {
            WindowButton::Minimize => "Minimize",
            WindowButton::Maximize if window.is_maximized() => "Restore",
            WindowButton::Maximize => "Maximize",
            WindowButton::Close => "Close",
        };
        let id = which.id();
        Some(
            div()
                .id(id)
                .group(id)
                .w(px(34.))
                .h_full()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .size(px(24.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(t.btn_fill())
                        .group_hover(id, |s| s.bg(rgb(t.rule_strong)))
                        .child(glyph),
                )
                .tooltip(move |_, cx| {
                    gpui::AppContext::new(cx, |_| crate::tree::Tip(tip.into())).into()
                })
                // A press on a button does not start a move of the window.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.bar = None;
                    match which {
                        WindowButton::Minimize => window.minimize_window(),
                        WindowButton::Maximize => window.zoom_window(),
                        // The window goes, and with the last window this client.
                        // skiffd keeps the sessions.
                        WindowButton::Close => window.remove_window(),
                    }
                    cx.notify();
                })),
        )
    }

    /// The title bar. `None`: the system draws one.
    pub fn title_bar(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        self.csd?;
        let t = self.tokens;
        let (left, right) = button_sides(cx);
        let side = |buttons: [Option<WindowButton>; 3]| {
            div().h_full().flex().items_center().px(px(4.)).children(
                buttons
                    .into_iter()
                    .flatten()
                    .filter_map(|b| self.window_button(b, window, cx)),
            )
        };
        let header = self.header_in_title();
        Some(
            div()
                .id("title-bar")
                .h(px(TITLE_H))
                .flex_none()
                .flex()
                .items_center()
                .bg(self.panel(t.frame))
                .border_b_1()
                .border_color(rgb(t.rule))
                // A press, then a move of the pointer, moves the window. A
                // press alone leaves the double-click to maximize.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.title_move = true;
                        if this.bar.take().is_some() {
                            cx.notify();
                        }
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.title_move = false),
                )
                .on_mouse_move(cx.listener(|this, _, window, _| {
                    if this.title_move {
                        this.title_move = false;
                        window.start_window_move();
                    }
                }))
                .on_click(|e: &ClickEvent, window, _| {
                    if e.click_count() == 2 {
                        window.zoom_window();
                    }
                })
                .on_mouse_down(MouseButton::Right, |e: &MouseDownEvent, window, _| {
                    window.show_window_menu(e.position);
                })
                .child(side(left))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px(px(12.))
                        .truncate()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(t.text_2))
                        .child(if self.live() { "Skiff live" } else { "Skiff" }),
                )
                .when(header, |d| {
                    d.child(
                        crate::ui::bar_button("title-search", "search", t.text_3, t.btn_fill())
                            .tooltip(|_, cx| {
                                gpui::AppContext::new(cx, |_| crate::tree::Tip("Search".into()))
                                    .into()
                            })
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_palette();
                                cx.notify();
                            })),
                    )
                    .child(self.menu_button(cx))
                })
                .child(side(right))
                .into_any_element(),
        )
    }

    /// The edges and corners that resize the window, over everything else.
    /// `None`: the system has them, or the window fills the screen.
    pub fn resize_edges(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let tiling = self.csd?;
        if window.is_maximized() || !window.is_resizable() {
            return None;
        }
        let t = self.tokens;
        let zone = |id: &'static str, edge: ResizeEdge, cursor: CursorStyle| {
            div()
                .id(id)
                .absolute()
                .occlude()
                .cursor(cursor)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.bar = None;
                        window.start_window_resize(edge);
                    }),
                )
        };
        let (e, c) = (px(EDGE), px(CORNER));
        let (ns, ew) = (CursorStyle::ResizeUpDown, CursorStyle::ResizeLeftRight);
        let (nwse, nesw) = (
            CursorStyle::ResizeUpLeftDownRight,
            CursorStyle::ResizeUpRightDownLeft,
        );
        let mut zones = Vec::new();
        // An edge at the screen's side does not resize. The corners come last: they are on top.
        if !tiling.top {
            zones.push(
                zone("edge-n", ResizeEdge::Top, ns)
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(e),
            );
        }
        if !tiling.bottom {
            zones.push(
                zone("edge-s", ResizeEdge::Bottom, ns)
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(e),
            );
        }
        if !tiling.left {
            zones.push(
                zone("edge-w", ResizeEdge::Left, ew)
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(e),
            );
        }
        if !tiling.right {
            zones.push(
                zone("edge-e", ResizeEdge::Right, ew)
                    .right_0()
                    .top_0()
                    .bottom_0()
                    .w(e),
            );
        }
        if !tiling.top && !tiling.left {
            zones.push(
                zone("edge-nw-x", ResizeEdge::TopLeft, nwse)
                    .top_0()
                    .left_0()
                    .w(c)
                    .h(e),
            );
            zones.push(
                zone("edge-nw-y", ResizeEdge::TopLeft, nwse)
                    .top_0()
                    .left_0()
                    .w(e)
                    .h(c),
            );
        }
        if !tiling.top && !tiling.right {
            zones.push(
                zone("edge-ne-x", ResizeEdge::TopRight, nesw)
                    .top_0()
                    .right_0()
                    .w(c)
                    .h(e),
            );
            zones.push(
                zone("edge-ne-y", ResizeEdge::TopRight, nesw)
                    .top_0()
                    .right_0()
                    .w(e)
                    .h(c),
            );
        }
        if !tiling.bottom && !tiling.left {
            zones.push(
                zone("edge-sw-x", ResizeEdge::BottomLeft, nesw)
                    .bottom_0()
                    .left_0()
                    .w(c)
                    .h(e),
            );
            zones.push(
                zone("edge-sw-y", ResizeEdge::BottomLeft, nesw)
                    .bottom_0()
                    .left_0()
                    .w(e)
                    .h(c),
            );
        }
        if !tiling.bottom && !tiling.right {
            zones.push(
                zone("edge-se-x", ResizeEdge::BottomRight, nwse)
                    .bottom_0()
                    .right_0()
                    .w(c)
                    .h(e),
            );
            zones.push(
                zone("edge-se-y", ResizeEdge::BottomRight, nwse)
                    .bottom_0()
                    .right_0()
                    .w(e)
                    .h(c),
            );
        }
        Some(
            deferred(
                div()
                    .absolute()
                    .inset_0()
                    // The window's own edge line: the system draws no frame.
                    .border_1()
                    .border_color(rgb(t.rule_strong))
                    .children(zones),
            )
            .with_priority(20)
            .into_any_element(),
        )
    }
}
