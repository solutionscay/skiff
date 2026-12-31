//! A Kit time field shares one tab stop with the schedule's other fields.
use super::with_at;
use crate::{Workspace, ledger::Stop, settings::stops::Kind, theme::Tokens};
use gpui::base::actions::{SelectNextColumn, SelectPrevColumn};
use gpui::{
    AnyElement, App, Context, IntoElement, RenderOnce, WeakEntity, Window,
    base::{HourCycle, TimeField, TimeFieldEvent, TimeFieldState},
    div,
    prelude::*,
    px, rgb,
};

const KEY: &str = "set.schedules.at";

#[derive(IntoElement)]
struct Clock {
    owner: WeakEntity<Workspace>,
    route: u64,
    at: (u8, u8),
    cycle: HourCycle,
    focused: bool,
    disabled: bool,
    tokens: Tokens,
}

impl RenderOnce for Clock {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let route = self.route;
        let owner = self.owner;
        let field = window.use_keyed_state(("schedule-clock", route), cx, move |window, cx| {
            cx.subscribe_self(move |_, event: &TimeFieldEvent, cx| {
                let TimeFieldEvent::Change(time) = event;
                let _ = owner.update(cx, |this, cx| {
                    if this.hosts.generation != route || !this.input_focused(KEY) {
                        return;
                    }
                    let Some(f) = &this.ledger.editor.form else {
                        return;
                    };
                    if f.making || f.limits.continuous {
                        return;
                    }
                    let at = (time.hour() as u8, time.minute() as u8);
                    this.sched_put_when(with_at(&f.when(), at), cx);
                });
            })
            .detach();
            TimeFieldState::new(window, cx)
        });
        field.update(cx, |state, cx| {
            state.set_hour_cycle(self.cycle, window, cx);
            // Kit retains a half-entered segment when the draft echoes the same time.
            if let Ok(time) = state
                .time()
                .with()
                .hour(self.at.0 as i8)
                .minute(self.at.1 as i8)
                .build()
            {
                state.set_time(time, window, cx);
            }
            if self.focused {
                state.focus(window, cx);
            }
        });
        let t = self.tokens;
        TimeField::new(KEY, &field)
            .disabled(self.disabled)
            .flex()
            .items_center()
            .h(px(28.))
            .px(px(6.))
            .rounded(px(6.))
            .bg(t.btn_fill())
            .text_color(rgb(t.text))
            .text_size(px(14.))
            .font_family("JetBrains Mono")
            .cursor_text()
            .render_segment(move |part, state, _, _| {
                part.px(px(3.))
                    .rounded(px(4.))
                    .when(state.is_selected(), |p| {
                        p.bg(rgb(t.text)).text_color(rgb(t.bg))
                    })
                    .into_any_element()
            })
    }
}

impl Workspace {
    pub(super) fn schedule_clock(&self, at: (u8, u8), c24: bool, cx: &Context<Self>) -> AnyElement {
        let disabled = self.ledger.editor.making();
        if !disabled && self.settings.is_none() {
            self.ledger.editor.stop(Stop::Field(KEY));
        }
        div()
            .relative()
            .flex_none()
            .when(!disabled, |d| {
                d.child(self.stop(KEY, Kind::Field, 0., 6., cx))
                    .children(self.sheet_marker())
                    .capture_any_mouse_down(cx.listener(|this, _, _, cx| {
                        this.input_focus = Some(KEY.into());
                        cx.notify();
                    }))
            })
            // Kit propagates Tab only after the last segment (Shift+Tab before the first).
            // Resume the same focus order as a text field in the owning surface.
            .on_action(cx.listener(|this, _: &SelectNextColumn, window, cx| {
                window.focus(&this.focus, cx);
                this.tab_key(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectPrevColumn, window, cx| {
                window.focus(&this.focus, cx);
                this.tab_key(true, window, cx);
            }))
            .child(Clock {
                owner: cx.weak_entity(),
                route: self.hosts.generation,
                at,
                cycle: if c24 { HourCycle::H23 } else { HourCycle::H12 },
                disabled,
                focused: !disabled
                    && self.input_focused(KEY)
                    && self.ctx.is_none()
                    && self.confirm.is_none(),
                tokens: self.tokens,
            })
            .into_any_element()
    }
}
