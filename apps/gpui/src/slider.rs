//! The window's sliders: GPUI Kit Base sliders with Skiff's track and thumb.
//! The Kit owns the pointer, the drag and the value's place on the track.
use gpui::{
    AnyElement, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement,
    Styled, Subscription, Window,
    base::slider::{SliderEvent, SliderState},
    base::{Slider, SliderIndicator, SliderThumb, SliderTrack},
    div,
    prelude::FluentBuilder,
    px, relative, rgb,
};

use crate::{Workspace, prompt::OPACITY_MIN, settings::stops::Kind};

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
        let opacity = cx.new(|_| {
            SliderState::new()
                .min(f32::from(OPACITY_MIN))
                .max(100.)
                .step(1.)
        });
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
    pub fn sliders_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, percent)) = &self.opacity {
            self.sync_slider(Which::Opacity, *percent, window, cx);
        }
    }

    pub fn sync_glass_slider(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_slider(Which::Glass, self.glass_level(), window, cx);
    }

    fn sync_slider(&self, which: Which, value: u8, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.sliders.state(which);
        let value = f32::from(value);
        if state.read(cx).value().end() != value {
            state.update(cx, |s, cx| s.set_value(value, window, cx));
        }
    }

    /// A slider: a 3px track and a 14px thumb that stays inside it.
    pub fn slider_el(&self, which: Which, enabled: bool, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let state = self.sliders.state(which);
        let part = state.read(cx).percentage().end;
        let slider = Slider::new(state).disabled(!enabled).w_full().child(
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
        );
        if which == Which::Opacity {
            return slider.into_any_element();
        }
        let (mark, handle) = self.stop_made("set.appearance.glass", Kind::Press, -3., 4., cx);
        div()
            .relative()
            .w_full()
            // Settings uses vertical arrows to move between rows.
            .capture_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, _, cx| {
                if e.keystroke.modifiers.modified() {
                    return;
                }
                this.kbd = true;
                cx.notify();
                let key = e.keystroke.key.as_str();
                if matches!(key, "up" | "down") {
                    this.stops_key(key, cx);
                    cx.stop_propagation();
                }
            }))
            .when_some(handle, |d, h| {
                let h = h.tab_stop(true);
                let slider = slider.accessibility_label(crate::i18n::tr("settings.glass")).track_focus(&h);
                d.capture_any_mouse_down(move |e, window, cx| {
                    if e.button == gpui::MouseButton::Left {
                        window.focus(&h, cx);
                    }
                })
                .child(slider)
            })
            .child(mark)
            .into_any_element()
    }
}
