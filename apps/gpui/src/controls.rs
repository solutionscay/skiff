//! The controls the window's own parts share, on GPUI Kit Base: the quiet
//! icon button and the standard button of `styles/buttons.css`, the thin
//! scrollbar, and the tooltips. A press on one of these buttons leaves the
//! window's focus where it is, so the terminal keeps the keys.
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use gpui::{
    App, AppContext, Bounds, Context, Entity, FontWeight, Global, InteractiveElement, IntoElement,
    ParentElement, Pixels, Render, ScrollHandle, SharedString, StatefulInteractiveElement, Styled,
    Window,
    base::{
        Button, Placement, Scrollbar, ScrollbarMode, Tooltip, TooltipDefaults, TooltipOverlay,
        TooltipRequest,
    },
    canvas, deferred, div, phi, px, rgb, svg,
};

use crate::{Workspace, icons, theme::Tokens, tree::rgba_of};

/// How long the pointer rests on a control before its tooltip shows, and how
/// long the tooltip of the next control shows at once after one goes.
const TIP_DELAY: Duration = Duration::from_millis(500);
const TIP_GRACE: Duration = Duration::from_millis(300);
/// The space between a control and its tooltip.
const TIP_GAP: f32 = 6.;

/// The colors of a tooltip, from the app's tokens: a menu's surface and edge.
#[derive(Clone, Copy, PartialEq)]
pub struct TipLook {
    bg: u32,
    rule: u32,
    text: u32,
}

impl Global for TipLook {}

impl TipLook {
    fn of(t: &Tokens) -> Self {
        Self {
            bg: t.bg_panel,
            rule: t.rule_strong,
            text: t.text,
        }
    }
}

/// A plain tooltip: the Kit's tooltip popup, with the look of a menu.
pub struct Tip(pub String);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = cx.try_global::<TipLook>().copied().unwrap_or(TipLook {
            bg: 0x1b2129,
            rule: 0x39424e,
            text: 0xe6e8eb,
        });
        Tooltip::new("tip")
            .max_w(px(360.))
            .px(px(8.))
            .py(px(4.))
            .rounded(px(4.))
            .border_1()
            .border_color(rgb(look.rule))
            .bg(rgb(look.bg))
            .shadow_md()
            .font_family("Inter")
            .text_color(rgb(look.text))
            .text_size(px(12.))
            .line_height(px(18.))
            // One line of the text is one line of the tooltip.
            .children(self.0.lines().map(|line| div().child(line.to_owned())))
    }
}

/// The window's tooltips: the Kit's overlay, the control that has the
/// tooltip, and the controls of the frame on screen.
#[derive(Clone)]
pub struct Tips {
    overlay: Entity<TooltipOverlay>,
    shown: Rc<Cell<Option<Bounds<Pixels>>>>,
    live: Rc<RefCell<Vec<Bounds<Pixels>>>>,
}

impl Tips {
    pub fn new(cx: &mut App) -> Self {
        // A tooltip shows and goes at once: no move from the last one.
        TooltipDefaults::new()
            .with_show_delay(TIP_DELAY)
            .with_grace_period(TIP_GRACE)
            .with_move_transition(false)
            .install(cx);
        Self {
            overlay: cx.new(|_| TooltipOverlay::new()),
            shown: Rc::default(),
            live: Rc::default(),
        }
    }

    /// Takes the tooltip away now.
    pub fn hide(&self, cx: &mut App) {
        self.shown.set(None);
        self.overlay.update(cx, |o, cx| o.hide(cx));
    }
}

/// The same control in two frames. A hover border moves a control's inner
/// box by its width, so the boxes can differ by a few px. A scroll moves it more.
fn same(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    let near = |a: Pixels, b: Pixels| (a - b).abs() <= px(4.);
    near(a.origin.x, b.origin.x)
        && near(a.origin.y, b.origin.y)
        && near(a.size.width, b.size.width)
        && near(a.size.height, b.size.height)
}

impl Workspace {
    /// Call at the start of a render: the tooltips take the app's colors, and
    /// the frame starts with no control.
    pub fn tips_begin(&self, cx: &mut App) {
        let look = TipLook::of(&self.tokens);
        if cx.try_global::<TipLook>() != Some(&look) {
            cx.set_global(look);
        }
        self.tips.live.borrow_mut().clear();
    }

    /// The tooltip layer, over everything else. A tooltip goes when its
    /// control moved or is no longer on screen: a scroll, a closed pane.
    pub fn tips_layer(&self) -> impl IntoElement + use<> {
        let tips = self.tips.clone();
        div().child(self.tips.overlay.clone()).child(
            // After every control of the frame, the ones in a menu too.
            deferred(canvas(
                move |_, _, cx| {
                    let gone = tips
                        .shown
                        .get()
                        .is_some_and(|at| !tips.live.borrow().iter().any(|b| same(*b, at)));
                    if gone {
                        tips.shown.set(None);
                        let overlay = tips.overlay.clone();
                        cx.defer(move |cx| overlay.update(cx, |o, cx| o.hide(cx)));
                    }
                },
                |_, _, _, _| {},
            ))
            .with_priority(usize::MAX / 2),
        )
    }

    /// Gives `el` a tooltip, under it. The pointer rests on the control
    /// before the tooltip shows. A press or a key takes it away: the window
    /// calls `Tips::hide` for each.
    pub fn tip<E>(&self, el: E, text: impl Into<SharedString>) -> E
    where
        E: StatefulInteractiveElement + ParentElement,
    {
        let text: SharedString = text.into();
        let at = Rc::new(Cell::new(Bounds::default()));
        let (seen, tips) = (at.clone(), self.tips.clone());
        let live = self.tips.live.clone();
        el.child(
            canvas(
                move |bounds, _, _| {
                    seen.set(bounds);
                    live.borrow_mut().push(bounds);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .on_hover(move |hovered, window, cx| {
            let bounds = at.get();
            if !*hovered {
                // The next control can have the tooltip already.
                if tips.shown.get().is_some_and(|at| same(at, bounds)) {
                    tips.shown.set(None);
                    tips.overlay.update(cx, |o, cx| o.request_hide(window, cx));
                }
                return;
            }
            tips.shown.set(Some(bounds));
            let text = text.clone();
            let request = TooltipRequest::new(bounds, move |_, cx| {
                cx.new(|_| Tip(text.to_string())).into()
            })
            .with_placement(Placement::Bottom)
            .with_offset(px(TIP_GAP));
            tips.overlay
                .update(cx, |o, cx| o.request_show(request, window, cx));
        })
    }

    /// A quiet icon button: a glyph in the third text color, and a rounded
    /// fill `fill` px wide and high in the middle of the click area under the
    /// pointer. The fill is stronger while pressed. The caller sets the size
    /// of the click area. `name`: what it does, for a screen reader.
    pub fn icon_btn(
        &self,
        id: impl Into<SharedString>,
        icon: &'static str,
        name: impl Into<SharedString>,
        glyph: f32,
        fill: (f32, f32),
    ) -> Button {
        let t = self.tokens;
        let id: SharedString = id.into();
        Button::new(id.clone())
            .focusable(false)
            .accessibility_label(name)
            .group(id.clone())
            .relative()
            .flex_none()
            .cursor_pointer()
            .child(
                div()
                    .id("fill")
                    .w(px(fill.0))
                    .h(px(fill.1))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .group_hover(id.clone(), |s| s.bg(t.btn_fill()))
                    .group_active(id.clone(), |s| s.bg(rgba_of(t.text, 0.14)))
                    .child(
                        svg()
                            .path(icons::path(icon))
                            .size(px(glyph))
                            .text_color(rgb(t.text_3))
                            .group_hover(id, |s| s.text_color(rgb(t.text))),
                    ),
            )
    }

    /// A standard button: words on a faint fill, stronger under the pointer.
    /// The caller sets its height, its padding and its text.
    pub fn std_btn(&self, id: impl Into<SharedString>) -> Button {
        let t = self.tokens;
        Button::new(id.into())
            .focusable(false)
            .flex_none()
            .line_height(phi())
            .rounded(px(6.))
            .cursor_pointer()
            .bg(t.btn_fill())
            .text_color(rgb(t.text))
            .hover(|s| s.bg(rgba_of(t.text, 0.14)))
    }

    /// The one main button of a page: solid, in the text color.
    pub fn main_btn(&self, id: impl Into<SharedString>) -> Button {
        let t = self.tokens;
        Button::new(id.into())
            .focusable(false)
            .flex_none()
            .line_height(phi())
            .rounded(px(6.))
            .cursor_pointer()
            .bg(rgb(t.text))
            .text_color(rgb(t.bg))
            .font_weight(FontWeight::SEMIBOLD)
            .hover(|s| s.bg(rgb(crate::theme::mix(t.text, t.bg, 0.14))))
    }

    /// `scrollbar-width: thin` in the strong rule color, on no track. Put it
    /// in the list's `relative` parent.
    pub fn thin_scrollbar(&self, handle: &ScrollHandle) -> Scrollbar {
        scrollbar(handle, rgb(self.tokens.rule_strong))
    }

    /// The overlay scrollbar of a list, as WebKitGTK draws it over a page:
    /// white on a dark theme and black on a light one, at 20%. Put it in the
    /// list's `relative` parent.
    pub fn overlay_scrollbar(&self, handle: &ScrollHandle) -> Scrollbar {
        let ink = if self.tokens.light { 0 } else { 0xffffff };
        scrollbar(handle, rgba_of(ink, 0.2))
    }
}

/// The window's one scrollbar: the Kit's, in `thumb` on no track. It shows
/// while the list has more than its room, as WebKitGTK's overlay scrollbar
/// does. The thumb is 3px wide, 3px from the edge, and 6px wide under the
/// pointer and in a drag.
pub fn scrollbar(handle: &ScrollHandle, thumb: impl Into<gpui::Hsla>) -> Scrollbar {
    let thumb = thumb.into();
    Scrollbar::vertical(handle)
        .mode(ScrollbarMode::Always)
        .styles(move |s| {
            s.track(|s| s.bg(gpui::transparent_black()))
                .thumb(|s| s.bg(thumb).width(px(3.)).inset(px(3.)).radius(px(1.5)))
                .thumb_hover(|s| s.bg(thumb).width(px(6.)).inset(px(3.)).radius(px(3.)))
                .thumb_active(|s| s.bg(thumb).width(px(6.)).inset(px(3.)).radius(px(3.)))
        })
}
