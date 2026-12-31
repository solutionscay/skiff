//! The Files dialog, as `appearance/imagesDialog.ts` and `.images-panel` of
//! `styles/images.css` draw it: the library as a gallery in a centered modal.
//! It shares the gallery of Settings › Files. Enter, a double-click or Insert
//! types the selected files into the pane that had the keys when the dialog
//! opened, then the dialog closes. Esc, its own key or a press outside closes it.
use crate::i18n;
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, FontWeight, InteractiveElement, IntoElement,
    Modifiers, MouseButton, ParentElement, RenderOnce, Styled, Window,
    base::{Dialog as KitDialog, DialogBackdrop, DialogClose, DialogPopup, DialogTitle},
    div, phi, px, rgb,
};

use super::{Dialog, PICK_SEARCH, State};
use crate::Workspace;

/// The width of the dialog, and the room it leaves at the window's sides and
/// over and under it.
const WIDTH: f32 = 1040.;
const SIDE: f32 = 32.;
const ROOM: f32 = 64.;

#[derive(IntoElement)]
struct Shell {
    view: Entity<Workspace>,
    host: FocusHandle,
    close: FocusHandle,
    field: bool,
    topmost: bool,
    backdrop: DialogBackdrop,
    popup: DialogPopup,
}

impl RenderOnce for Shell {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if self.topmost && !self.field && !self.host.contains_focused(window, cx) {
            self.close.focus(window, cx);
        }
        let cancel = self.view.clone();
        KitDialog::new(cx)
            // Delete can open a confirmation over the library.
            .stacked_layer(1, 0, self.topmost)
            .focus_handle(self.host)
            .accessibility_label(i18n::tr("images.title"))
            .on_cancel(move |_, window, cx| {
                cancel.update(cx, |this, cx| {
                    this.close_images(window, cx);
                    cx.notify();
                });
                false
            })
            .on_ok(move |_, window, cx| {
                self.view.update(cx, |this, cx| {
                    if self.close.is_focused(window) {
                        this.close_images(window, cx);
                    } else {
                        this.files_insert(window, cx);
                    }
                    cx.notify();
                });
                false
            })
            .backdrop(self.backdrop)
            .popup(self.popup)
    }
}

impl Workspace {
    /// File › Files…: opens the dialog, or closes the open one.
    pub fn toggle_images(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.images.is_some() {
            return self.close_images(window, cx);
        }
        // The library is this computer's: it has no files of a remote Host.
        if self.local_only(i18n::tr("images.title")) {
            return;
        }
        // The dialog has the gallery to itself.
        if self.settings.is_some() {
            self.close_settings(window, cx);
        }
        self.ctx = None;
        self.palette = None;
        // The pane that has the keys now. It loses Insert when it closes.
        let target = self.active.clone().filter(|id| self.find(id).is_some());
        self.images = Some(Dialog {
            files: State::default(),
            target,
            fresh: true,
            back: self.keys.clone(),
            opener: window.focused(cx),
            host: cx.focus_handle(),
            close: cx.focus_handle(),
            grid: cx.focus_handle().tab_stop(true),
        });
        self.input_set(PICK_SEARCH, "", false);
        self.load_files(cx);
    }

    /// The library was read, or files went. The search field takes the keys
    /// at the first read. Close takes the keys in an empty library.
    pub(super) fn images_settle(&mut self) {
        let Some(d) = &mut self.images else { return };
        let fresh = std::mem::take(&mut d.fresh);
        if d.files.list.is_empty() {
            if self.input_focused(PICK_SEARCH) {
                self.input_focus = None;
            }
        } else if fresh {
            self.input_focus = Some(PICK_SEARCH.to_owned());
        }
    }

    /// Closes the dialog. What had the keys has them again.
    pub(super) fn close_images(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.images.take() else { return };
        self.inputs_clear(PICK_SEARCH);
        self.keys = d.back;
        d.opener
            .filter(|h| h.is_rendered(window))
            .as_ref()
            .unwrap_or(&self.focus)
            .focus(window, cx);
    }

    /// A key while the dialog is open. False: the key types into the search field.
    pub fn images_key(
        &mut self,
        key: &str,
        m: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let main = if cfg!(target_os = "macos") {
            m.platform
        } else {
            m.control
        };
        // Esc and the dialog's own key close it.
        if key == "escape" || key == "f" && main && m.shift && m.alt {
            self.close_images(window, cx);
            return true;
        }
        let bare = !m.control && !m.alt && !m.platform;
        let Some(d) = &self.images else { return false };
        // The editor forwards its own Tab actions. The Kit traps ordinary
        // Tab on the buttons and gallery.
        if key == "tab" && bare {
            if m.shift {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            if !d.host.contains_focused(window, cx) {
                d.close.focus(window, cx);
            }
            return true;
        }
        if d.grid.is_focused(window) {
            self.gallery_key(key, m, window, cx);
            return true;
        }
        if !self.input_focused(PICK_SEARCH) {
            return false;
        }
        match key {
            "enter" => self.files_insert(window, cx),
            "down" if bare && !m.shift => {
                if let Some(first) = self.files_shown().first().map(|i| i.path.clone()) {
                    self.input_focus = None;
                    d.grid.focus(window, cx);
                    if let Some(st) = self.gallery_mut()
                        && st.now.is_none()
                    {
                        st.sel = [first.clone()].into();
                        st.anchor = Some(first.clone());
                        st.now = Some(first);
                    }
                }
            }
            "up" => {}
            _ => return false,
        }
        true
    }

    /// `.set-head` of the dialog: its title, then the Esc key cap.
    fn images_head(&self, close: &FocusHandle) -> AnyElement {
        let t = self.tokens;
        div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .bg(rgb(t.bg))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                DialogTitle::new()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(i18n::tr("images.title")),
            )
            .child(DialogClose::new().trigger(|button| {
                button
                    .track_focus(close)
                    .focus_visible(|s| s.border_color(rgb(t.text_3)))
                    .accessibility_label(i18n::tr("dialog.close"))
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(t.rule_strong))
                    .font_family("JetBrains Mono")
                    .text_size(px(11.))
                    .line_height(phi())
                    .text_color(rgb(t.text_2))
                    .cursor_pointer()
                    .hover(|s| s.border_color(rgb(t.text_3)).text_color(rgb(t.text)))
                    .child("Esc")
            }))
            .into_any_element()
    }

    /// The dialog over the window: the scrim, then the panel with the head,
    /// the tool row and the gallery.
    pub fn images_view(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let d = self.images.as_ref()?;
        let t = self.tokens;
        let room = window.viewport_size();
        let width = WIDTH.min(f32::from(room.width) - SIDE).max(240.);
        let height = (f32::from(room.height) - ROOM).max(160.);
        // The panel's 1px line is inside its width.
        let (tools, gallery) = self.gallery_parts(width - 2., window, cx);
        Some(
            Shell {
                view: cx.entity(),
                host: d.host.clone(),
                close: d.close.clone(),
                field: self.input_focused(PICK_SEARCH),
                topmost: self.confirm.is_none(),
                backdrop: DialogBackdrop::new()
                    .absolute()
                    .size_full()
                    .bg(t.scrim())
                    .child(div().absolute().size_full().occlude().on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            this.close_images(window, cx);
                            cx.notify();
                        }),
                    )),
                popup: DialogPopup::new()
                    .w(px(width))
                    .h(px(height))
                    .flex()
                    .flex_col()
                    .rounded(px(8.))
                    .overflow_hidden()
                    .bg(rgb(t.bg))
                    .border_1()
                    .border_color(rgb(t.rule_strong))
                    .shadow_lg()
                    .child(self.images_head(&d.close))
                    .child(tools)
                    .child(gallery),
            }
            .into_any_element(),
        )
    }
}
