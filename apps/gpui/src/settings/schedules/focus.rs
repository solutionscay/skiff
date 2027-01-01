//! Settings owns its stops. Ledger and Mission share the editor's display order.
use super::State;
use crate::{Keys, Workspace, ledger::Stop};
use gpui::{App, Context, FocusHandle, InteractiveElement, Window};

impl State {
    // The ordinal in the visible list changes when a rule reveals a field
    // or a pending Host action disables a button. Keep the identity stable.
    fn named_control(&self, id: &str, cx: &App) -> (Stop, FocusHandle) {
        let mut handles = self.handles.borrow_mut();
        let next = handles.len();
        handles
            .entry(id.to_owned())
            .or_insert_with(|| (Stop::Control(next), cx.focus_handle()))
            .clone()
    }

    pub(super) fn handle(&self, id: &str, cx: &App) -> FocusHandle {
        self.named_control(id, cx).1
    }

    pub(super) fn control(&self, id: &str, cx: &App) -> (Stop, FocusHandle) {
        let (stop, handle) = self.named_control(id, cx);
        self.controls
            .borrow_mut()
            .push((stop, Some(handle.clone())));
        (stop, handle)
    }

    pub(super) fn member(&self, stop: Stop, handle: &FocusHandle, entry: bool) {
        if entry
            && let Some((_, focus)) = self
                .controls
                .borrow_mut()
                .iter_mut()
                .find(|(s, _)| *s == stop)
        {
            *focus = Some(handle.clone());
        }
        self.members.borrow_mut().push((stop, handle.clone()));
    }

    fn focused_stop(&self, window: &Window) -> Option<Stop> {
        self.controls
            .borrow()
            .iter()
            .find(|(_, h)| h.as_ref().is_some_and(|h| h.is_focused(window)))
            .map(|(s, _)| *s)
            .or_else(|| {
                self.members
                    .borrow()
                    .iter()
                    .find(|(_, h)| h.is_focused(window))
                    .map(|(s, _)| *s)
            })
    }
}

impl Workspace {
    /// The shared Select uses this handle outside Settings.
    pub(crate) fn schedule_picker_handle(&self, id: &str, cx: &App) -> Option<FocusHandle> {
        (self.settings.is_none() && id.starts_with("sched-pk:"))
            .then(|| self.ledger.editor.handle(id, cx))
    }

    // Accessible activation can open the picker without a preceding mouse down.
    pub(crate) fn take_schedule_picker(&mut self, id: &str) -> bool {
        let st = &self.ledger.editor;
        let Some((stop, _)) = st.handles.borrow().get(id).cloned() else {
            return false;
        };
        if st.page().is_none()
            || !(self.mission.open || self.ledger_shown())
            || !st.controls.borrow().iter().any(|(s, _)| *s == stop)
        {
            return false;
        }
        self.take_schedule_stop(stop);
        true
    }

    pub(crate) fn schedule_keys<T: InteractiveElement>(&self, element: T, cx: &Context<Self>) -> T {
        element
            .on_action(cx.listener(|this, _: &crate::input::TabKey, window, cx| {
                this.schedule_tab(false, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &crate::input::TabBackKey, window, cx| {
                    this.schedule_tab(true, window, cx)
                }),
            )
    }

    /// Called after field sync, when no dialog or menu owns the keys.
    pub(crate) fn schedule_focus_sync(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.settings.is_some() || self.input_focus.is_some() {
            return false;
        }
        if self.mission.open && self.schedule_board_focus(window, cx) {
            return true;
        }
        let st = &self.ledger.editor;
        if st.page().is_none()
            || (!self.mission.open && (self.keys != Keys::Ledger || !self.ledger_shown()))
        {
            return false;
        }
        if !self.mission.open && self.stop_on(Stop::Back) && !st.making() {
            window.focus(&st.handle("lg-back", cx), cx);
            return true;
        }
        let want = st
            .controls
            .borrow()
            .iter()
            .find(|(s, _)| self.stop_on(*s))
            .cloned();
        let Some((stop, Some(handle))) = want else {
            // The workspace clears the painted stop on every mouse down,
            // including a press inside a Select popup. Keep its owner focused.
            if self.mission.open
                && let Some(stop) = st.focused_stop(window)
            {
                self.take_sheet_stop(stop);
                return true;
            }
            return false;
        };
        if st.focused_stop(window) != Some(stop) {
            window.focus(&handle, cx);
            if self.mission.open {
                st.reveal_sheet_stop(stop);
            }
        }
        true
    }

    pub(super) fn schedule_pointer<T: InteractiveElement>(
        &self,
        element: T,
        stop: Stop,
        cx: &Context<Self>,
    ) -> T {
        element.on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                this.take_schedule_stop(stop);
                cx.notify();
            }),
        )
    }

    pub(crate) fn take_schedule_stop(&mut self, stop: Stop) {
        if self.mission.open {
            self.take_sheet_stop(stop);
        } else {
            self.keys = Keys::Ledger;
            self.ledger.stop = Some(stop);
        }
    }

    /// Keep the editor's wrapping order even while a Kit control owns focus.
    fn schedule_tab(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.is_some() || self.input_focus.is_some() {
            return cx.propagate();
        }
        if self.ledger.editor.page().is_some()
            && let Some(stop) = self.ledger.editor.focused_stop(window)
        {
            self.take_schedule_stop(stop);
        }
        window.focus(&self.focus, cx);
        self.tab_key(back, window, cx);
    }
}
