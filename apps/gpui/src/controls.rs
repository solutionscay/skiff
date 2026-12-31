//! The controls the window's own parts share, on GPUI Kit Base: the quiet
//! icon button and the standard button of `styles/buttons.css`, the thin
//! scrollbar, and the tooltips. A press on one of these buttons leaves the
//! window's focus where it is, so the terminal keeps the keys.
use std::{
    cell::{Cell, RefCell},
    panic::Location,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    App, AppContext, Bounds, Context, DispatchPhase, Entity, FontWeight, Global,
    InteractiveElement, IntoElement, MouseMoveEvent, ParentElement, Pixels, Point, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Window,
    base::{
        Button, Placement, Radio, Scrollbar, ScrollbarAxis, ScrollbarMode, Tooltip,
        TooltipDefaults, TooltipOverlay, TooltipRequest,
    },
    canvas, deferred, div, phi, px, rgb, svg,
};

use crate::{
    Workspace, icons,
    theme::{CONTROL_RADIUS, LABEL_SIZE, SMALL_RADIUS, Tokens},
    tree::rgba_of,
};

/// Picking the current value also confirms the dialog. Kit calls on_change
/// only for unchecked radios, so the checked one needs the confirm action.
pub(crate) fn dialog_radio(
    id: SharedString,
    checked: bool,
    confirm: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> Radio {
    let radio = Radio::new(id).checked(checked);
    if checked {
        radio.on_click(confirm)
    } else {
        radio.on_change(move |_, event, window, cx| confirm(event, window, cx))
    }
}

/// How long the pointer rests on a control before its tooltip shows, and how
/// long the tooltip of the next control shows at once after one goes.
const TIP_DELAY: Duration = Duration::from_millis(500);
const TIP_GRACE: Duration = Duration::from_millis(300);
/// The space between a control and its tooltip.
const TIP_GAP: f32 = 6.;

/// WebKitGTK's overlay scrollbar stays this long after its list shows, scrolls
/// or has the pointer move over it. Then it fades out.
const BAR_HOLD: Duration = Duration::from_secs(2);
const BAR_FADE: Duration = Duration::from_millis(250);

/// One overlay scrollbar: the code that draws it and where its list is.
type BarKey = (&'static Location<'static>, Point<Pixels>);

/// What an overlay scrollbar last showed, and when its list last had activity.
struct Bar {
    key: BarKey,
    offset: Point<Pixels>,
    max: Point<Pixels>,
    at: Instant,
    /// A timer runs to the end of the hold.
    wake: bool,
}

thread_local! {
    static BARS: RefCell<Vec<Bar>> = const { RefCell::new(Vec::new()) };
}

/// How much of the thumb shows: all of it for the hold, then less with an
/// ease-out cubic, as WebKit's fade.
fn bar_alpha(at: Instant, now: Instant) -> f32 {
    let idle = now.saturating_duration_since(at);
    if idle <= BAR_HOLD {
        return 1.;
    }
    let left = 1. - (idle - BAR_HOLD).as_secs_f32() / BAR_FADE.as_secs_f32();
    left.max(0.).powi(3)
}

/// Records the list's scroll at a render. A new list and a scroll are
/// activity. Gives the key of the scrollbar and how much of the thumb shows.
fn bar_seen(place: &'static Location<'static>, handle: &ScrollHandle) -> (BarKey, f32) {
    let bounds = handle.bounds();
    let key = (place, bounds.origin);
    let (offset, max) = (handle.offset(), handle.max_offset());
    // A list that has not shown yet has no size.
    let new = bounds.size.height <= px(0.);
    let now = Instant::now();
    let alpha = BARS.with_borrow_mut(|bars| {
        if let Some(b) = bars.iter_mut().find(|b| b.key == key) {
            if new || b.offset != offset || b.max != max {
                (b.offset, b.max, b.at) = (offset, max, now);
            }
            return bar_alpha(b.at, now);
        }
        // A list that moved leaves its old record. The oldest record goes.
        if bars.len() >= 64
            && let Some(old) = (0..bars.len()).min_by_key(|&i| bars[i].at)
        {
            bars.swap_remove(old);
        }
        bars.push(Bar {
            key,
            offset,
            max,
            at: now,
            wake: false,
        });
        1.
    });
    (key, alpha)
}

/// After the layout of a frame: a scroll since the render asks for a new
/// render, a fade asks for its next frame, and a hold starts its one timer.
fn bar_frame(key: BarKey, handle: &ScrollHandle, alpha: f32, window: &mut Window, cx: &mut App) {
    let (offset, max) = (handle.offset(), handle.max_offset());
    let now = Instant::now();
    let (moved, rest) = BARS.with_borrow_mut(|bars| {
        let Some(b) = bars.iter_mut().find(|b| b.key == key) else {
            return (false, None);
        };
        let moved = b.offset != offset || b.max != max;
        let hold = !b.wake && (max.x > px(0.) || max.y > px(0.)) && bar_alpha(b.at, now) >= 1.;
        if hold {
            b.wake = true;
        }
        let rest = hold.then(|| (b.at + BAR_HOLD).saturating_duration_since(now));
        (moved, rest)
    });
    if moved || (alpha > 0. && alpha < 1.) {
        window.request_animation_frame();
    }
    if let Some(rest) = rest {
        cx.spawn(async move |cx| {
            cx.background_executor().timer(rest).await;
            BARS.with_borrow_mut(|bars| {
                if let Some(b) = bars.iter_mut().find(|b| b.key == key) {
                    b.wake = false;
                }
            });
            // The render after the hold starts the fade, or the next hold.
            cx.refresh();
        })
        .detach();
    }
}

/// The pointer moved over the list. True when the thumb has to show again.
fn bar_touch(key: BarKey) -> bool {
    let now = Instant::now();
    BARS.with_borrow_mut(|bars| {
        let Some(b) = bars.iter_mut().find(|b| b.key == key) else {
            return false;
        };
        let hidden = bar_alpha(b.at, now) < 1.;
        b.at = now;
        hidden && (b.max.x > px(0.) || b.max.y > px(0.))
    })
}

/// A list that kept its scroll shows again: its overlay scrollbar shows too.
pub fn overlay_scrollbar_show(handle: &ScrollHandle) {
    let (origin, now) = (handle.bounds().origin, Instant::now());
    BARS.with_borrow_mut(|bars| {
        for b in bars.iter_mut().filter(|b| b.key.1 == origin) {
            b.at = now;
        }
    });
}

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
            .rounded(px(SMALL_RADIUS))
            .border_1()
            .border_color(rgb(look.rule))
            .bg(rgb(look.bg))
            .shadow_md()
            .font_family("Inter")
            .text_color(rgb(look.text))
            .text_size(px(LABEL_SIZE))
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
    /// Sync Kit with the app theme. Tooltips follow the current workspace scope.
    pub fn tips_begin(&self, cx: &mut App) {
        self.app_tokens.install(cx);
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
                    .rounded(px(CONTROL_RADIUS))
                    .flex()
                    .items_center()
                    .justify_center()
                    .group_hover(id.clone(), |s| s.bg(t.btn_fill()))
                    .group_active(id.clone(), |s| s.bg(t.btn_press()))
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
            .rounded(px(CONTROL_RADIUS))
            .cursor_pointer()
            .bg(t.btn_fill())
            .text_color(rgb(t.text))
            .hover(|s| s.bg(t.btn_press()))
    }

    /// The one main button of a page: solid, in the text color.
    pub fn main_btn(&self, id: impl Into<SharedString>) -> Button {
        let t = self.tokens;
        Button::new(id.into())
            .focusable(false)
            .flex_none()
            .line_height(phi())
            .rounded(px(CONTROL_RADIUS))
            .cursor_pointer()
            .bg(rgb(t.text))
            .text_color(rgb(t.bg))
            .font_weight(FontWeight::SEMIBOLD)
            .hover(|s| s.bg(t.main_hover()))
    }

    /// `scrollbar-width: thin` in the strong rule color, on no track. Put it
    /// in the list's `relative` parent.
    pub fn thin_scrollbar(&self, handle: &ScrollHandle) -> Scrollbar {
        scrollbar(handle, rgb(self.tokens.rule_strong))
    }

    /// The overlay scrollbar of a list, as WebKitGTK draws it over a page:
    /// white on a dark theme and black on a light one, at 20%. It shows when
    /// the list shows, scrolls or has the pointer move over it, and fades out
    /// after the hold. Put it in the list's `relative` parent.
    #[track_caller]
    pub fn overlay_scrollbar(&self, handle: &ScrollHandle) -> impl IntoElement + use<> {
        self.overlay_scrollbar_on(handle, ScrollbarAxis::Vertical)
    }

    #[track_caller]
    pub fn overlay_scrollbar_on(
        &self,
        handle: &ScrollHandle,
        axis: ScrollbarAxis,
    ) -> impl IntoElement + use<> {
        let (key, alpha) = bar_seen(Location::caller(), handle);
        let ink = if self.tokens.light { 0 } else { 0xffffff };
        let seen = handle.clone();
        div()
            .absolute()
            .inset_0()
            .child(scrollbar(handle, rgba_of(ink, 0.2 * alpha)).axis(axis))
            .child(
                canvas(
                    move |_, window, cx| bar_frame(key, &seen, alpha, window, cx),
                    move |bounds, _, window, _| {
                        window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, _| {
                            if phase == DispatchPhase::Bubble
                                && bounds.contains(&e.position)
                                && bar_touch(key)
                            {
                                window.refresh();
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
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
