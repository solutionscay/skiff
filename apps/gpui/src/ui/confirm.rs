//! The modal for an action that cannot be undone, as `actionDialog` of
//! `ui/dialogParts.ts` does it. It is a GPUI Kit Base `Dialog`: the Kit owns
//! the modal layer, the focus trap, Enter and Escape. The action button has
//! the keys when it opens. Tab goes between Cancel and the action and stays in
//! the dialog. Enter and Space press the button with the keys. Esc, Cancel and
//! a press outside cancel. No key and no press reaches the app behind it, and
//! the row or the terminal that had the keys has them again when it closes.
use std::{
    cell::Cell,
    hash::{DefaultHasher, Hash, Hasher},
};

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, FontWeight, InteractiveElement,
    IntoElement, MouseButton, ParentElement, RenderOnce, Styled, Window,
    base::{Button, Dialog, DialogBackdrop, DialogDescription, DialogPopup, DialogTitle},
    div, px, rgb,
};

use super::{Act, Confirm};
use crate::{Workspace, theme::Tokens, tree::rgba_of};

thread_local! {
    /// The dialog on screen, and whether Cancel has the keys in it. The
    /// window's focus stays on the dialog itself, so the dialog keeps its own stop.
    static STOP: Cell<(u64, bool)> = const { Cell::new((0, false)) };
    /// The window reads Tab for the dialog.
    static TRAP: Cell<bool> = const { Cell::new(false) };
}

/// One dialog from the next: its words.
fn mark(c: &Confirm) -> u64 {
    let mut h = DefaultHasher::new();
    (&c.title, &c.body, &c.action).hash(&mut h);
    h.finish().max(1)
}

/// Cancel has the keys in this dialog. A dialog that just opened gives them to its action.
fn on_cancel(c: &Confirm) -> bool {
    let now = mark(c);
    let (seen, cancel) = STOP.get();
    if seen != now {
        STOP.set((now, false));
        return false;
    }
    cancel
}

/// Tab stays in the dialog. GPUI Kit binds Tab to the window's next stop, and
/// a bound key is no keydown for the window: the dialog takes Tab before the
/// binding does, so the keys cannot go to a field behind the dialog.
fn trap(cx: &Context<Workspace>) {
    if TRAP.replace(true) {
        return;
    }
    cx.spawn(async move |view, cx| {
        cx.update(|cx| {
            cx.intercept_keystrokes(move |event, _, cx| {
                if event.keystroke.key != "tab" {
                    return;
                }
                let took = view.update(cx, |this, cx| {
                    let Some(c) = &this.confirm else { return false };
                    // Two stops: Tab and Shift+Tab both go to the other one.
                    let cancel = on_cancel(c);
                    STOP.set((mark(c), !cancel));
                    this.kbd = true;
                    cx.notify();
                    true
                });
                if took.unwrap_or(false) {
                    cx.stop_propagation();
                }
            })
            .detach();
        });
    })
    .detach();
}

/// The dialog over the Kit's `Dialog`: the ground, the panel with its title,
/// the words and the two buttons.
#[derive(IntoElement)]
struct Panel {
    view: Entity<Workspace>,
    focus: FocusHandle,
    t: Tokens,
    title: String,
    body: String,
    action: String,
    /// The action starts something: the main button, not the red one.
    go: bool,
    /// Cancel has the keys, and the keyboard is in use.
    cancel: bool,
    kbd: bool,
}

impl RenderOnce for Panel {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = self.t;
        let go = self.go;
        let room = window.viewport_size();
        let run = |view: &Entity<Workspace>, accept: bool| {
            let view = view.clone();
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                view.update(cx, |this, cx| {
                    if accept {
                        this.confirm_accept(window, cx);
                    } else {
                        this.confirm_cancel();
                    }
                    cx.notify();
                });
            }
        };
        // The stop with the keys shows a 1px line, after keyboard use only.
        let ring = |on: bool, ink: u32| {
            if on && self.kbd {
                rgb(ink).into()
            } else {
                gpui::transparent_black()
            }
        };
        // `.confirm-cancel` and `.confirm-act`: they split the foot evenly. A
        // press leaves the window's focus where it is.
        let button = |id: &'static str| {
            Button::new(id)
                .focusable(false)
                .flex_1()
                .min_w_0()
                .h(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .border_1()
                .cursor_pointer()
                .text_size(px(13.))
        };
        let pressed = rgba_of(t.text, 0.14);
        let escape = run(&self.view, false);
        let enter = self.view.clone();
        let ground = run(&self.view, false);
        Dialog::new(cx)
            // The window's focus handle: the dialog has the keys, and they go
            // back to the row or the terminal when it closes.
            .focus_handle(self.focus)
            .accessibility_label(self.title.clone())
            // The app closes the dialog.
            .on_cancel(move |e, window, cx| {
                escape(e, window, cx);
                false
            })
            // Enter presses the button with the keys.
            .on_ok(move |_, window, cx| {
                enter.update(cx, |this, cx| {
                    this.confirm_key("enter", window, cx);
                    cx.notify();
                });
                false
            })
            .backdrop(
                DialogBackdrop::new()
                    .absolute()
                    .size_full()
                    .bg(t.scrim())
                    .child(
                        // What is under the dialog takes no pointer. A press here cancels.
                        div()
                            .id("confirm-overlay")
                            .absolute()
                            .size_full()
                            .occlude()
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                cx.stop_propagation();
                                ground(&ClickEvent::default(), window, cx);
                            }),
                    ),
            )
            .popup(
                DialogPopup::new()
                    .w(px(480.))
                    .max_w(room.width - px(32.))
                    .max_h(room.height - px(32.))
                    .flex()
                    .flex_col()
                    .rounded(px(8.))
                    .overflow_hidden()
                    .bg(rgb(t.bg_panel))
                    .border_1()
                    .border_color(rgb(t.rule_strong))
                    .text_size(px(13.))
                    .text_color(rgb(t.text))
                    .font_family("Inter")
                    .child(
                        DialogTitle::new()
                            .h(px(56.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .px(px(20.))
                            .border_b_1()
                            .border_color(rgb(t.rule))
                            .text_size(px(16.))
                            .font_weight(FontWeight::BOLD)
                            .truncate()
                            .child(self.title),
                    )
                    .child(
                        DialogDescription::new()
                            .px(px(20.))
                            .py(px(16.))
                            .border_b_1()
                            .border_color(rgb(t.rule))
                            .line_height(px(21.))
                            .text_color(rgb(t.text_2))
                            .flex()
                            .flex_col()
                            .children(
                                self.body
                                    .lines()
                                    .map(|l| div().min_h(px(21.)).child(l.to_owned())),
                            ),
                    )
                    .child(
                        div()
                            .h(px(56.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(20.))
                            .child(
                                button("confirm-cancel")
                                    .bg(t.btn_fill())
                                    .border_color(ring(self.cancel, t.text))
                                    .hover(move |s| s.bg(pressed))
                                    .text_color(rgb(t.text))
                                    .child("Cancel")
                                    .on_click(run(&self.view, false)),
                            )
                            .child(
                                button("confirm-act")
                                    .bg(rgb(if go { t.text } else { t.danger }))
                                    .border_color(ring(
                                        !self.cancel,
                                        if go { t.working } else { t.text },
                                    ))
                                    .hover(move |s| {
                                        s.bg(rgb(if go {
                                            crate::theme::mix(t.text, t.bg, 0.14)
                                        } else {
                                            crate::theme::mix(t.danger, 0xffffff, 0.1)
                                        }))
                                    })
                                    .text_color(rgb(if go { t.bg } else { t.danger_text }))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(self.action)
                                    .on_click(run(&self.view, true)),
                            ),
                    ),
            )
    }
}

impl Workspace {
    /// Cancel changes nothing: a drop that waited for this confirm is dropped.
    fn confirm_cancel(&mut self) {
        self.confirm = None;
        self.pending_drop = None;
        STOP.set((0, false));
    }

    /// Runs the action the person confirmed.
    fn confirm_accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        STOP.set((0, false));
        if let Some(c) = self.confirm.take() {
            self.run(c.act, window, cx);
        }
    }

    /// A key of the dialog. The Kit's dialog takes Enter and Escape before
    /// the window has them, and sends them here.
    pub fn confirm_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = &self.confirm else { return };
        let cancel = on_cancel(c);
        match key {
            "enter" | "space" if cancel => self.confirm_cancel(),
            "enter" | "space" => self.confirm_accept(window, cx),
            "escape" => self.confirm_cancel(),
            _ => {}
        }
    }

    pub fn confirm_view(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let Some(c) = self.confirm.as_ref() else {
            STOP.set((0, false));
            return None;
        };
        trap(cx);
        Some(
            Panel {
                view: cx.entity(),
                focus: self.focus.clone(),
                t: self.tokens,
                title: c.title.clone(),
                body: c.body.clone(),
                action: c.action.clone(),
                // A takeover's confirm starts something.
                go: matches!(c.act, Act::SkipperRun(..) | Act::JoinFleet(..)),
                cancel: on_cancel(c),
                kbd: self.kbd,
            }
            .into_any_element(),
        )
    }
}
