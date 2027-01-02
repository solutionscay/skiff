//! The modal for an action that cannot be undone, as `actionDialog` of
//! `ui/dialogParts.ts` does it. It is a GPUI Kit Base `AlertDialog`: the Kit owns
//! the modal layer, the focus trap, Tab, Enter and Escape. Cancel and the
//! action are the Kit's tab stops. Task removal starts on Cancel.
//! Tab and Shift+Tab go between the two and stay in the dialog. Enter
//! and Space press the button with the keys. Esc, Cancel and a press outside
//! cancel. No key and no press reaches the app behind it, and the row or the
//! terminal that had the keys has them again when it closes.
use crate::i18n;
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, FontWeight, InteractiveElement,
    IntoElement, MouseButton, ParentElement, RenderOnce, StatefulInteractiveElement, Styled,
    Window,
    base::{AlertDialog, DialogDescription, DialogPopup, DialogTitle},
    div,
    prelude::FluentBuilder,
    px, rgb,
};

use super::Act;
use crate::{
    Workspace,
    prompt::{
        CONFIRM, CONFIRM_ACT, CONFIRM_CANCEL, dialog_backdrop, foot_button, stop, stop_has_keys,
    },
    theme::Tokens,
    tree::rgba_of,
};

/// The dialog over the Kit's `AlertDialog`: the ground, the panel with its title,
/// the words and the two buttons.
#[derive(IntoElement)]
struct Panel {
    view: Entity<Workspace>,
    focus: FocusHandle,
    t: Tokens,
    title: String,
    body: String,
    warnings: Vec<AnyElement>,
    action: String,
    /// The action starts something: the main button, not the red one.
    go: bool,
    cancel_first: bool,
    disabled: bool,
    selection: bool,
    restart: bool,
    when_idle: bool,
    host: crate::hosts::recovery::Dialog,
    /// A field behind the dialog has the keys.
    field: bool,
}

impl RenderOnce for Panel {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = self.t;
        let go = self.go || self.host.go;
        let failed = self.host.output.is_some();
        let running = self.host.running;
        let copy = self.host.output.map(|output| {
            let label = i18n::tr("hosts.copyOutput");
            foot_button("host-copy-output", "host-copy-output", label, t, cx)
                .bg(t.btn_fill())
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(output.clone()))
                })
        });
        let room = window.viewport_size();
        let top = self.view.read(cx).dialog_top();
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
        // Pick the initial button again if the focused button disappears.
        if !self.field && !self.focus.contains_focused(window, cx) {
            let first = if self.cancel_first || running || failed {
                CONFIRM_CANCEL
            } else {
                CONFIRM_ACT
            };
            window.focus(&stop(first, cx), cx);
        }
        // An opening shortcut gives the action focus without a navigation ring.
        // Once Tab leaves it, keep the ring on the return trip as well.
        let initial = window.use_state(cx, |_, _| std::cell::Cell::new(true));
        if !stop_has_keys(CONFIRM_ACT, window) || self.view.read(cx).kbd {
            initial.read(cx).set(false);
        }
        let solid = !go && initial.read(cx).get();
        let cancel_label = if failed {
            i18n::tr("update.close")
        } else if self.restart {
            i18n::tr("daemon.cancel")
        } else {
            i18n::tr("dialog.cancel")
        };
        let pressed = rgba_of(t.text, 0.14);
        let escape = run(&self.view, false);
        let enter = self.view.clone();
        let ground = run(&self.view, false);
        let idle = self.when_idle.then(|| {
            let view = self.view.clone();
            let label = i18n::tr("daemon.whenIdle");
            let button = foot_button("daemon-idle", "daemon-idle", label, t, cx)
                .bg(t.btn_fill())
                .hover(move |s| s.bg(pressed))
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| this.restart_when_idle(cx));
                });
            self.view.read(cx).tip(button, crate::i18n::tr("daemon.whenIdleTitle"))
        });
        let announcement = if self.selection {
            format!("{}\n{}", self.title, self.body)
        } else {
            self.title.clone()
        };
        AlertDialog::new(cx)
            .pt(top)
            // The dialog's own focus handle: the Kit keeps Tab between the
            // two buttons under it.
            .focus_handle(self.focus)
            .accessibility_label(announcement)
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
                dialog_backdrop(top, t)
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
                    .max_h(room.height - top - px(32.))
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
                            .text_color(rgb(if failed { t.error_text } else { t.text }))
                            .child(div().flex_1().min_w_0().truncate().child(self.title))
                            .children(self.host.count.map(|count| {
                                div()
                                    .flex_none()
                                    .font_family("JetBrains Mono")
                                    .text_size(px(12.))
                                    .text_color(rgb(if failed { t.error_text } else { t.text_3 }))
                                    .child(count)
                            })),
                    )
                    .children(self.host.progress)
                    .child(
                        DialogDescription::new()
                            .when(self.selection, |d| d.min_h_0())
                            .px(px(20.))
                            .py(px(if running { 0. } else { 16. }))
                            .border_b_1()
                            .border_color(rgb(t.rule))
                            .line_height(px(21.))
                            .text_color(rgb(t.text_2))
                            .flex()
                            .flex_col()
                            .map(|d| {
                                let lines = self.body.lines()
                                    .map(|l| div().min_h(px(21.)).child(l.to_owned()));
                                if self.selection {
                                    // Only the summary can scroll in a short window.
                                    d.child(div().id("end-summary").min_h_0()
                                        .overflow_y_scroll().children(lines))
                                } else {
                                    d.children(lines)
                                }
                            })
                            .children((!self.warnings.is_empty()).then(|| {
                                let scroll = crate::prompt::scroll("confirm-skippers");
                                let list = div()
                                    .id("confirm-skippers")
                                    .track_scroll(&scroll)
                                    .min_h_0()
                                    .max_h(px(if self.restart { 280. } else { f32::from(room.height) }))
                                    .overflow_y_scroll()
                                    .children(self.warnings);
                                div()
                                    .relative()
                                    .min_h_0()
                                    .flex()
                                    .flex_col()
                                    .child(list)
                                    .child(self.view.read(cx).overlay_scrollbar(&scroll))
                            })),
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
                                foot_button("confirm-cancel", CONFIRM_CANCEL, cancel_label, t, cx)
                                    .bg(t.btn_fill())
                                    .hover(move |s| s.bg(pressed))
                                    .text_color(rgb(t.text))
                                    .disabled(self.host.locked)
                                    .styles(|s| s.disabled(|s| s.opacity(0.45)))
                                    .on_click(run(&self.view, false)),
                            )
                            .children(idle)
                            .children(copy)
                            .child(
                                foot_button("confirm-act", CONFIRM_ACT, self.action, t, cx)
                                    .when(solid, |b| b.focus_visible(|s| s))
                                    .disabled(running || self.disabled)
                                    .styles(|s| s.disabled(|s| s.opacity(0.45)))
                                    .bg(rgb(if go { t.text } else { t.danger }))
                                    .hover(move |s| {
                                        s.bg(rgb(if go {
                                            crate::theme::mix(t.text, t.bg, 0.14)
                                        } else {
                                            crate::theme::mix(
                                                t.danger,
                                                if t.light { 0 } else { 0xffffff },
                                                0.1,
                                            )
                                        }))
                                    })
                                    .text_color(rgb(if go { t.bg } else { t.danger_text }))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .on_click(run(&self.view, true)),
                            ),
                    ),
            )
    }
}

impl Workspace {
    /// Cancel changes nothing: a drop that waited for this confirm is dropped.
    fn confirm_cancel(&mut self) {
        if self.host_running() {
            self.host_cancel_run();
            return;
        }
        #[cfg(target_os = "macos")]
        if matches!(self.confirm.as_ref().map(|c| &c.act), Some(Act::InstallUpdate)) {
            crate::macos_update::reply(false);
        }
        self.confirm = None;
        self.pending_drop = None;
    }

    /// Runs the action the person confirmed.
    fn confirm_accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.host_running() {
            return;
        }
        if matches!(self.confirm.as_ref().map(|c| &c.act), Some(Act::Selection(_, batch)) if !batch.eligible()) {
            return;
        }
        if let Some(c) = self.confirm.take() {
            self.run(c.act, window, cx);
        }
    }

    /// A key of the dialog. The Kit's dialog takes Enter and Escape before
    /// the window has them, and sends them here. Enter presses the button
    /// with the keys. Cancel-first dialogs require focus on the action.
    /// Space is the button's own key.
    pub fn confirm_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirm.is_none() {
            return;
        }
        match key {
            "enter" if stop_has_keys("host-copy-output", window) => {
                if let Some(c) = &self.confirm
                    && let Some(out) = self.host_dialog(&c.act).output
                {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(out));
                }
            }
            "enter" if stop_has_keys(CONFIRM_CANCEL, window) => self.confirm_cancel(),
            "enter" if stop_has_keys("daemon-idle", window) => self.restart_when_idle(cx),
            "enter" if self.confirm_cancel_first() && !stop_has_keys(CONFIRM_ACT, window) => {}
            "enter" => self.confirm_accept(window, cx),
            "escape" => self.confirm_cancel(),
            _ => {}
        }
    }

    fn confirm_cancel_first(&self) -> bool {
        matches!(
            self.confirm.as_ref().map(|c| &c.act),
            Some(Act::Selection(..) | Act::RemoveTaskType(..) | Act::RemoveAgent(_) | Act::RestartDaemon(_))
        )
    }

    pub fn confirm_view(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let c = self.confirm.as_ref()?;
        let restart = matches!(c.act, Act::RestartDaemon(_));
        let go = matches!(c.act, Act::InstallCli(..) | Act::SkipperRun(..) | Act::JoinFleet(..));
        #[cfg(target_os = "macos")]
        let go = go || matches!(c.act, Act::InstallUpdate);
        let cancel_first = self.confirm_cancel_first();
        // Fingerprints and session names must stay readable in a short window.
        let host = matches!(&c.act, Act::Pick(k, _) if k.starts_with("set.hosts."));
        let mut body = c.body.clone();
        let mut warnings = match &c.act {
            Act::RestartDaemon(_) => {
                body = self.restart_summary();
                self.restart_rows()
            }
            _ => Vec::new(),
        };
        if host && !body.is_empty() {
            warnings.extend(body.lines().map(|line| {
                let mut d = div().min_h(px(21.)).child(line.to_owned());
                if line.contains("  SHA256:") {
                    d = d.font_family("JetBrains Mono").text_size(px(12.));
                }
                d.into_any_element()
            }));
            body.clear();
        }
        Some(
            Panel {
                view: cx.entity(),
                focus: stop(CONFIRM, cx),
                t: self.tokens,
                title: c.title.clone(),
                body,
                warnings,
                host: self.host_dialog(&c.act),
                action: c.action.clone(),
                // A takeover's confirm starts something.
                go,
                cancel_first,
                disabled: matches!(&c.act, Act::Selection(_, batch) if !batch.eligible()),
                selection: matches!(c.act, Act::Selection(..)),
                restart,
                when_idle: restart && self.daemon_working() > 0,
                field: self.input_focus.is_some() && !cancel_first,
            }
            .into_any_element(),
        )
    }
}
