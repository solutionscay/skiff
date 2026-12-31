//! Editable settings choices. Base transfers the Combobox semantics to the
//! editor. The Popup list follows its active option without taking focus.
use gpui::{
    AccessibleAction, AnyElement, ClickEvent, Context, InteractiveElement, IntoElement, Modifiers,
    MouseButton, ParentElement, Pixels, Point, Role, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled,
    base::{
        Button, Combobox, Popup,
        input::{Enter, Escape, SignatureHelpNext},
    },
    div,
    prelude::FluentBuilder,
    px, rgb, svg,
};

use super::Look;
use crate::{Workspace, i18n::tr, icons, settings::stops::Kind, tree::rgba_of};

pub const ZONE: &str = "set.appearance.zone";

pub(crate) struct OptionRow {
    pub label: String,
    pub value: String,
    pub hint: String,
    pub selected: bool,
}

pub(super) struct Choices {
    rows: Vec<OptionRow>,
    visible: Vec<usize>,
    active: usize,
    scroll: ScrollHandle,
}

impl Choices {
    fn new(rows: Vec<OptionRow>) -> Self {
        let active = rows.iter().position(|r| r.selected).unwrap_or(0);
        let scroll = ScrollHandle::new();
        scroll.scroll_to_item(active);
        Self {
            visible: (0..rows.len()).collect(),
            rows,
            active,
            scroll,
        }
    }
}

impl Workspace {
    pub(super) fn choice_contains(&self, field: &str, at: Point<Pixels>) -> bool {
        (field == ZONE || Self::open_command_row(field).is_some())
            && (self.choice_trigger_contains(field, at)
                || self
                    .inputs
                    .get(field)
                    .and_then(|s| s.choices.as_ref())
                    .is_some_and(|c| c.scroll.bounds().contains(&at)))
    }

    fn show_choices(&mut self, field: &str) {
        let rows = if field == ZONE {
            self.zone_options()
        } else if let Some(rows) = self.command_options(field) {
            rows
        } else {
            return;
        };
        if let Some(slot) = self.inputs.get_mut(field) {
            slot.choices = Some(Choices::new(rows));
            self.input_focus = Some(field.into());
            if field == ZONE {
                self.input_tabbed = true;
            }
        }
    }

    pub(super) fn close_choices(&mut self, field: &str) {
        if let Some(slot) = self.inputs.get_mut(field) {
            slot.choices = None;
        }
        if field == ZONE {
            self.input_put(field, &self.zone_value());
        }
    }

    pub(super) fn filter_zone(&mut self) {
        if !self.inputs.get(ZONE).is_some_and(|s| s.choices.is_some()) {
            self.show_choices(ZONE);
            self.input_tabbed = false;
        }
        let Some(slot) = self.inputs.get_mut(ZONE) else {
            return;
        };
        let Some(c) = slot.choices.as_mut() else {
            return;
        };
        let query = slot.text.trim().to_lowercase();
        c.visible = c
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                r.label.to_lowercase().contains(&query) || r.hint.to_lowercase().contains(&query)
            })
            .map(|(i, _)| i)
            .collect();
        c.active = 0;
        c.scroll.scroll_to_item(0);
    }

    fn choose_option(&mut self, field: &str, index: Option<usize>, cx: &mut Context<Self>) {
        let Some(c) = self.inputs.get(field).and_then(|s| s.choices.as_ref()) else {
            return;
        };
        let Some(&i) = c.visible.get(index.unwrap_or(c.active)) else {
            return;
        };
        let value = c.rows[i].value.clone();
        self.close_choices(field);
        self.input_focus = Some(field.into());
        if field == ZONE {
            self.look_pick(ZONE, &value, cx);
            self.input_tabbed = true;
        } else {
            self.command_pick(field, &value, cx);
        }
        cx.notify();
    }

    pub(super) fn choice_key(
        &mut self,
        field: &str,
        key: &str,
        m: Modifiers,
        cx: &mut Context<Self>,
    ) -> bool {
        if m.shift
            || m.control
            || m.platform
            || (field != ZONE && Self::open_command_row(field).is_none())
        {
            return false;
        }
        if matches!((key, m.alt), ("down", true) | ("f4", false)) {
            if !self.inputs.get(field).is_some_and(|s| s.choices.is_some()) {
                self.show_choices(field);
            }
            return true;
        }
        if m.alt {
            return false;
        }
        let Some(c) = self.inputs.get_mut(field).and_then(|s| s.choices.as_mut()) else {
            if field == ZONE && matches!(key, "enter" | "down" | "up") {
                self.show_choices(field);
                return true;
            }
            return false;
        };
        match key {
            "escape" => self.close_choices(field),
            "enter" => self.choose_option(field, None, cx),
            "up" | "down" if c.visible.is_empty() => {}
            "up" | "down" => {
                let n = c.visible.len();
                c.active = (c.active + if key == "up" { n - 1 } else { 1 }) % n;
                c.scroll.scroll_to_item(c.active);
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn editable_choice(
        &self,
        field: &str,
        saved: &str,
        hint: &str,
        error: Option<String>,
        mono: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let Some(slot) = self.inputs.get(field) else {
            return div().into_any_element();
        };
        let Some(kit) = &slot.kit else {
            return div().into_any_element();
        };
        let t = self.tokens;
        let label = self.field_label(field, hint);
        let focused = self.input_focused(field);
        let open = slot.choices.is_some();
        let bad = error.is_some();
        let id = field.to_owned();
        let arrow = Button::new(SharedString::from(format!("open-list:{field}")))
            .focusable(false)
            .accessibility_label(tr("gpui.openList"))
            .w(px(28.))
            .h_full()
            .flex_none()
            .justify_end()
            .pr(px(11.))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|s| s.bg(t.btn_fill()))
            .child(
                svg()
                    .path(icons::path("pick"))
                    .w(px(10.))
                    .h(px(5.))
                    .flex_none()
                    .text_color(rgb(t.text_3)),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if open {
                    this.close_choices(&id);
                } else {
                    this.show_choices(&id);
                }
                cx.notify();
            }));
        let id = field.to_owned();
        let editor = self
            .field_editor(
                field,
                Look {
                    mono,
                    size: 13.,
                    medium: false,
                },
                t.text,
                hint,
                cx,
            )
            .when(field == ZONE && !open, |d| {
                d.on_click(cx.listener(|this, _, _, cx| {
                    this.show_choices(ZONE);
                    cx.notify();
                }))
            })
            // The input context binds Alt+Down to signature help before raw keydown.
            .capture_action(cx.listener(move |this, _: &SignatureHelpNext, _, cx| {
                if !open {
                    this.show_choices(&id);
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .capture_action(cx.listener(|this, _: &Enter, window, cx| {
                this.input_own_key("enter", false, window, cx);
            }))
            .when(open, |d| {
                d.capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    // Handle Escape before Settings closes the whole page.
                    if let Some(field) = this.input_focus.clone() {
                        this.close_choices(&field);
                        window.prevent_default();
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
            });
        let trigger = div().size_full().p(px(4.)).child(
            div()
                .size_full()
                .relative()
                .flex()
                .items_center()
                .pl(px(12.))
                .rounded(px(6.))
                .when(mono || focused, |d| d.bg(rgba_of(t.text, 0.06)))
                .when(!mono, |d| d.hover(|s| s.bg(t.btn_fill())))
                .when(bad, |d| d.border_1().border_color(rgb(t.error)).pl(px(11.)))
                .when(focused && !bad, |d| {
                    d.border_1().border_color(rgb(t.text_3)).pl(px(11.))
                })
                .child(self.stop(field, Kind::Field, 0., 6., cx))
                .child(editor)
                .children(error.map(|e| {
                    div()
                        .flex_none()
                        .max_w(px(280.))
                        .pl(px(8.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(rgb(t.error_text))
                        .child(e)
                }))
                .child(arrow),
        );
        let popup = Popup::new(SharedString::from(format!("options:{field}")), trigger)
            .size_full()
            .when_some(slot.choices.as_ref(), |popup, c| {
                popup.content(self.choice_list(field, &label, c, cx))
            });
        let change = cx.entity();
        let confirm = cx.entity();
        let id = field.to_owned();
        let pick = id.clone();
        Combobox::new(SharedString::from(format!("combo:{field}")))
            .size_full()
            .open(open)
            .content_focus_handle(&kit.handle(cx))
            .accessibility_label(label)
            .accessibility_value(if saved.is_empty() { hint } else { saved }.to_owned())
            .on_open_change(move |open, _, cx| {
                change.update(cx, |this, cx| {
                    if open {
                        this.show_choices(&id);
                    } else {
                        this.close_choices(&id);
                    }
                    cx.notify();
                })
            })
            .on_confirm(move |_, cx| {
                confirm.update(cx, |this, cx| this.choose_option(&pick, None, cx))
            })
            .child(popup)
            .into_any_element()
    }

    fn choice_list(&self, field: &str, label: &str, c: &Choices, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let active = (!c.visible.is_empty()).then_some(c.active);
        let color = self.project_color(None);
        let mut list = div()
            .id("choices")
            .role(Role::ListBox)
            .aria_label(label.to_owned())
            .a11y_synthetic_children(move |builder| {
                let list = builder.parent_node();
                if let Some(&option) = active.and_then(|i| list.children().get(i)) {
                    list.set_active_descendant(option);
                }
            })
            .occlude()
            .w(px(360.))
            .max_h(px(320.))
            .flex()
            .flex_col()
            .track_scroll(&c.scroll)
            .overflow_y_scroll()
            .rounded(px(8.))
            .bg(rgb(t.bg_panel))
            .border_1()
            .border_color(rgb(t.rule_strong))
            .shadow_md()
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            });
        if c.visible.is_empty() {
            list = list.child(div().p(px(12.)).child(tr("switcher.noMatch")));
        }
        for (i, &row) in c.visible.iter().enumerate() {
            let r = &c.rows[row];
            let id = field.to_owned();
            let view = cx.entity();
            let pick = id.clone();
            let hover = id.clone();
            let name = format!("{} {}", r.label, r.hint);
            list = list.child(
                div()
                    .id(("option", row))
                    .role(Role::ListBoxOption)
                    .aria_label(name)
                    .aria_selected(r.selected)
                    .h(px(32.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(px(10.))
                    .gap(px(8.))
                    .cursor_pointer()
                    .when(Some(i) == active, |d| {
                        d.aria_active_descendant()
                            .bg(rgba_of(color, 0.22))
                            .border_l_2()
                            .border_color(rgb(color))
                            .pl(px(8.))
                    })
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if let Some(c) =
                            this.inputs.get_mut(&hover).and_then(|s| s.choices.as_mut())
                            && c.active != i
                        {
                            c.active = i;
                            cx.notify();
                        }
                    }))
                    .child(div().w(px(14.)).when(r.selected, |d| {
                        d.child(svg().path(icons::path("indicators-check")).size(px(14.)))
                    }))
                    .child(div().flex_1().min_w_0().truncate().child(r.label.clone()))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(t.text_3))
                            .child(r.hint.clone()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.choose_option(&id, Some(i), cx);
                    }))
                    .on_a11y_action(AccessibleAction::Click, move |_, _, cx| {
                        view.update(cx, |this, cx| this.choose_option(&pick, Some(i), cx));
                    }),
            );
        }
        list.into_any_element()
    }
}
