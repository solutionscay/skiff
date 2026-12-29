//! The window's sliders: GPUI Kit Base sliders with Skiff's track and thumb.
//! The Kit owns the pointer, the drag and the value's place on the track.
use gpui::{
    AnyElement, AppContext, Context, Entity, IntoElement, ParentElement,
    Styled, Subscription, Window,
    base::slider::{SliderEvent, SliderState},
    base::{Slider, SliderIndicator, SliderThumb, SliderTrack},
    prelude::FluentBuilder,
    px, relative, rgb,
};

use crate::{Workspace, prompt::OPACITY_MIN};

/// The two sliders: Settings › Appearance › Glass, and a project's background opacity.
pub struct Sliders {
    glass: Entity<SliderState>,
    opacity: Entity<SliderState>,
    _events: [Subscription; 2],
}

#[derive(Clone, Copy, PartialEq)]
pub enum Which {
    Glass,
    Opacity,
}

impl Sliders {
    pub fn new(cx: &mut Context<Workspace>) -> Self {
        let glass = cx.new(|_| SliderState::new().min(0.).max(100.).step(5.));
        let opacity =
            cx.new(|_| SliderState::new().min(f32::from(OPACITY_MIN)).max(100.).step(1.));
        let events = [
            cx.subscribe(&glass, |this, _, event: &SliderEvent, cx| {
                if let SliderEvent::Change(value) = event {
                    this.look_slide(value.end().round() as u8, cx);
                    cx.notify();
                }
            }),
            cx.subscribe(&opacity, |this, _, event: &SliderEvent, cx| {
                if let (SliderEvent::Change(value), Some((_, percent))) = (event, &mut this.opacity)
                {
                    *percent = value.end().round() as u8;
                    cx.notify();
                }
            }),
        ];
        Self {
            glass,
            opacity,
            _events: events,
        }
    }

    fn state(&self, which: Which) -> &Entity<SliderState> {
        match which {
            Which::Glass => &self.glass,
            Which::Opacity => &self.opacity,
        }
    }
}

impl Workspace {
    /// Before each frame: each slider stands on the app's value.
    pub fn sliders_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let values = [
            (Which::Glass, Some(f32::from(self.glass_level()))),
            (
                Which::Opacity,
                self.opacity.as_ref().map(|(_, p)| f32::from(*p)),
            ),
        ];
        for (which, value) in values {
            let state = self.sliders.state(which).clone();
            if let Some(value) = value
                && state.read(cx).value().end() != value
            {
                state.update(cx, |s, cx| s.set_value(value, window, cx));
            }
        }
    }

    /// A slider: a 3px track and a 14px thumb that stays inside it.
    pub fn slider_el(&self, which: Which, enabled: bool, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let state = self.sliders.state(which);
        let part = state.read(cx).percentage().end;
        Slider::new(state)
            .disabled(!enabled)
            .w_full()
            .child(
                SliderTrack::new(state)
                    .disabled(!enabled)
                    .w_full()
                    .h(px(14.))
                    .flex()
                    .items_center()
                    .when(enabled, |d| d.cursor_pointer())
                    .child(
                        SliderIndicator::new(state)
                            .relative()
                            .w_full()
                            .h(px(3.))
                            .bg(rgb(t.rule_strong))
                            .child(
                                SliderThumb::new(state)
                                    .disabled(!enabled)
                                    .absolute()
                                    .top(px(-5.5))
                                    .left(relative(part))
                                    .ml(px(-14. * part))
                                    .size(px(14.))
                                    .rounded(px(7.))
                                    .border_2()
                                    .border_color(rgb(t.bg_panel))
                                    .bg(rgb(t.working)),
                            ),
                    ),
            )
            .into_any_element()
    }
}
