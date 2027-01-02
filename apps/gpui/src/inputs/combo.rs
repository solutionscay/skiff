//! Editable settings choices. Base transfers the Combobox semantics to the
//! editor. The Popup list follows its active option without taking focus.
use gpui::{
    AccessibleAction, AnyElement, ClickEvent, Context, FocusHandle, InteractiveElement,
    IntoElement, Modifiers,
    MouseButton, ParentElement, Pixels, Point, Role, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled,
    base::{
        Button, Combobox, Popup,
        input::{Enter, Escape, SignatureHelpNext},
    },
    div,
    prelude::FluentBuilder,
    px, relative, rgb, svg,
};

use super::Look;
use crate::{
    Workspace,
    i18n::tr,
    ledger::K_WORKTREE,
    icons,
    settings::{
        schedules::{K_PROJECT_PICK, K_SKIPPER, K_TYPE_PICK},
        stops::Kind,
    },
    tree::rgba_of,
};

pub const ZONE: &str = "set.appearance.zone";

#[derive(Default)]
pub(crate) struct OptionRow {
    pub label: String,
    pub value: String,
    pub hint: String,
    pub selected: bool,
    /// The head of the row's group. Empty: the list has no groups.
    pub group: String,
    /// The Skipper whose face leads the row, by owner key.
    pub face: Option<String>,
    /// The project mark or the agent glyph that leads the row.
    pub mark: Option<RowMark>,
    /// The row shows only for typed text: a picker opens on its groups.
    pub search_only: bool,
    /// Changed files in words and the added and removed lines: at the
    /// right, in the green and red of the Changes head.
    pub count: Option<(String, u32, u32)>,
    /// A state word at the right, in its color.
    pub state: Option<(String, u32)>,
}

/// What leads a picker's row.
pub(crate) enum RowMark {
    /// A project's letters in its color, by name.
    Project(String),
    /// An agent's glyph in its color.
    Agent { agent: String, command: Option<String> },
}

/// A picker's trigger: what it shows, and where its keys are.
pub(crate) struct Pick {
    /// The project mark or agent glyph before the name.
    pub lead: Option<AnyElement>,
    /// The picked name, or the words that ask for a pick.
    pub value: String,
    /// The grey text after the name.
    pub hint: String,
    /// Nothing is picked: the value shows dim.
    pub empty: bool,
    /// The trigger's place in its editor's tab order.
    pub handle: FocusHandle,
    /// The mark of the trigger's place in its editor.
    pub mark: Option<AnyElement>,
    /// The editor's keys are on the trigger.
    pub lit: bool,
    /// The width of the popup.
    pub width: f32,
    /// This copy of the picker is in sight: it shows the popup.
    pub front: bool,
    pub disabled: bool,
}

/// What a combobox outside a Settings row adds to its trigger.
pub(crate) struct Inline {
    /// Shown before the text.
    pub lead: Option<AnyElement>,
    /// The mark of the control's place in its editor.
    pub mark: Option<AnyElement>,
    /// The width of the list.
    pub width: f32,
    /// This copy of the field is in sight: it shows the list.
    pub front: bool,
}

pub(super) struct Choices {
    rows: Vec<OptionRow>,
    visible: Vec<usize>,
    active: usize,
    scroll: ScrollHandle,
    /// Typed text: the list shows no group heads.
    flat: bool,
}

impl Choices {
    fn new(rows: Vec<OptionRow>) -> Self {
        let visible: Vec<usize> = (0..rows.len()).filter(|&i| !rows[i].search_only).collect();
        let active = visible.iter().position(|&i| rows[i].selected).unwrap_or(0);
        let scroll = ScrollHandle::new();
        let list = Self {
            visible,
            rows,
            active,
            scroll,
            flat: false,
        };
        list.reveal();
        list
    }

    /// The visible row `i` starts a group: its head shows over it.
    fn heads(&self, i: usize) -> bool {
        let group = &self.rows[self.visible[i]].group;
        !self.flat
            && !group.is_empty()
            && (i == 0 || self.rows[self.visible[i - 1]].group != *group)
    }

    /// The place of the visible row `i` in the list, after the heads over it.
    fn item(&self, i: usize) -> usize {
        i + (0..=i.min(self.visible.len().saturating_sub(1)))
            .filter(|n| self.visible.get(*n).is_some() && self.heads(*n))
            .count()
    }

    fn reveal(&self) {
        self.scroll.scroll_to_item(self.item(self.active));
    }
}

/// The rows a picker shows for `query`, lowercase. No text: the rows of its
/// groups. Typed text: each row whose name has it, once, in list order.
fn pick_visible(rows: &[OptionRow], query: &str) -> Vec<usize> {
    if query.is_empty() {
        return (0..rows.len()).filter(|&i| !rows[i].search_only).collect();
    }
    let mut seen: Vec<&str> = Vec::new();
    let mut out = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        if r.label.to_lowercase().contains(query) && !seen.contains(&r.value.as_str()) {
            seen.push(&r.value);
            out.push(i);
        }
    }
    out
}

/// The fields with a list of choices.
fn listed(field: &str) -> bool {
    field == ZONE
        || field == K_SKIPPER
        || field == K_WORKTREE
        || picks(field)
        || Workspace::open_command_row(field).is_some()
}

/// The fields whose text filters the list.
pub(super) fn filters(field: &str) -> bool {
    field == ZONE || field == K_SKIPPER || field == K_WORKTREE || picks(field)
}

/// The search fields of the project and task type pickers.
fn picks(field: &str) -> bool {
    field == K_PROJECT_PICK || field == K_TYPE_PICK || crate::task_dialog::picks(field)
}

impl Workspace {
    pub(super) fn choice_contains(&self, field: &str, at: Point<Pixels>) -> bool {
        listed(field)
            && (self.choice_trigger_contains(field, at)
                || field == K_SKIPPER && self.schedule_skipper_contains(at)
                || field == K_WORKTREE && self.worktree_picker_contains(at)
                || picks(field) && !crate::task_dialog::picks(field) && self.schedule_pick_contains(field, at)
                || self
                    .inputs
                    .get(field)
                    .and_then(|s| s.choices.as_ref())
                    .is_some_and(|c| c.scroll.bounds().contains(&at)))
    }

    fn show_choices(&mut self, field: &str) {
        let rows = if field == ZONE {
            self.zone_options()
        } else if field == K_SKIPPER {
            self.schedule_skipper_options()
        } else if field == K_WORKTREE {
            self.worktree_options()
        } else if crate::task_dialog::picks(field) {
            self.task_pick_options(field)
        } else if picks(field) {
            self.schedule_pick_options(field)
        } else if let Some(rows) = self.command_options(field) {
            rows
        } else {
            return;
        };
        if let Some(slot) = self.inputs.get_mut(field) {
            slot.choices = Some(Choices::new(rows));
            self.input_focus = Some(field.into());
            if filters(field) {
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
        } else if picks(field) {
            // The search starts empty, and the keys go back to the picker.
            self.input_put(field, "");
            if self.input_focused(field) {
                self.input_focus = None;
            }
            if crate::task_dialog::picks(field) {
                self.task_pick_closed(field);
            } else {
                self.schedule_pick_closed(field);
            }
        } else if field == K_SKIPPER
            && let Some(name) = self.schedule_skipper_value()
        {
            self.input_put(field, &name);
        } else if field == K_WORKTREE {
            self.input_put(field, &self.worktree_value());
        }
    }

    /// The field's text changed: the list shows the rows with that text.
    pub(super) fn filter_choices(&mut self, field: &str) {
        if !self.inputs.get(field).is_some_and(|s| s.choices.is_some()) {
            self.show_choices(field);
            self.input_tabbed = false;
        }
        let Some(slot) = self.inputs.get_mut(field) else {
            return;
        };
        let Some(c) = slot.choices.as_mut() else {
            return;
        };
        let query = slot.text.trim().to_lowercase();
        if picks(field) {
            c.visible = pick_visible(&c.rows, &query);
            c.flat = !query.is_empty();
            c.active = if query.is_empty() {
                c.visible
                    .iter()
                    .position(|&i| c.rows[i].selected)
                    .unwrap_or(0)
            } else {
                0
            };
            c.reveal();
            return;
        }
        // A filtered list shows each choice once, in the last group that has it.
        let rows = &c.rows;
        c.visible = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                r.label.to_lowercase().contains(&query) || r.hint.to_lowercase().contains(&query)
            })
            .filter(|(i, r)| {
                query.is_empty()
                    || r.group.is_empty()
                    || !rows[i + 1..].iter().any(|later| later.value == r.value)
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
        if crate::task_dialog::picks(field) {
            self.close_choices(field);
            self.task_pick(field, &value);
            cx.notify();
            return;
        }
        if picks(field) {
            self.close_choices(field);
            self.schedule_pick(field, &value, cx);
            cx.notify();
            return;
        }
        self.close_choices(field);
        self.input_focus = Some(field.into());
        if field == ZONE {
            self.look_pick(ZONE, &value, cx);
            self.input_tabbed = true;
        } else if field == K_SKIPPER {
            self.pick_schedules("set.schedules.owner", &value, cx);
            if let Some(name) = self.schedule_skipper_value() {
                self.input_put(field, &name);
            }
            self.input_tabbed = true;
        } else if field == K_WORKTREE {
            self.pick_worktree(&value);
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
            || !listed(field)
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
            if filters(field) && matches!(key, "enter" | "down" | "up") {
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
                c.reveal();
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
        self.choice_box(field, saved, hint, error, mono, None, cx)
    }

    /// The same combobox in an editor that is not a Settings row: it has the
    /// height of a control, and the editor owns its place in the tab order.
    pub(crate) fn inline_choice(
        &self,
        field: &str,
        saved: &str,
        hint: &str,
        inline: Inline,
        cx: &Context<Self>,
    ) -> AnyElement {
        self.choice_box(field, saved, hint, None, false, Some(inline), cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn choice_box(
        &self,
        field: &str,
        saved: &str,
        hint: &str,
        error: Option<String>,
        mono: bool,
        inline: Option<Inline>,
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
        let front = inline.as_ref().is_none_or(|i| i.front);
        let open = slot.choices.is_some() && front;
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
            .when(filters(field) && !open, |d| {
                let id = field.to_owned();
                d.on_click(cx.listener(move |this, _, _, cx| {
                    this.show_choices(&id);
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
        let plain = inline.is_none();
        let (lead, mark, width) = match inline {
            Some(i) => (i.lead, i.mark, i.width),
            None => (None, None, 360.),
        };
        let trigger = div().size_full().when(plain, |d| d.p(px(4.))).child(
            div()
                .size_full()
                .relative()
                .flex()
                .items_center()
                .pl(px(if plain { 12. } else { 10. }))
                .rounded(px(6.))
                .when(!plain, |d| d.gap(px(6.)).bg(t.btn_fill()))
                .when(plain && (mono || focused), |d| d.bg(rgba_of(t.text, 0.06)))
                .when(plain && !mono, |d| d.hover(|s| s.bg(t.btn_fill())))
                .when(bad, |d| d.border_1().border_color(rgb(t.error)).pl(px(11.)))
                .when(focused && !bad, |d| {
                    d.border_1()
                        .border_color(rgb(t.text_3))
                        .pl(px(if plain { 11. } else { 9. }))
                })
                .when(plain, |d| d.child(self.stop(field, Kind::Field, 0., 6., cx)))
                .children(mark)
                .children(lead)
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
            .when_some(slot.choices.as_ref().filter(|_| front), |popup, c| {
                popup.content(self.choice_list(field, &label, c, width, cx))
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

    fn choice_list(
        &self,
        field: &str,
        label: &str,
        c: &Choices,
        width: f32,
        cx: &Context<Self>,
    ) -> AnyElement {
        self.choice_rows(field, label, c, width, true, cx)
    }

    /// The list of a combobox. `framed`: it is the whole popup, with its
    /// own edge. A picker's popup has its search field over the list.
    fn choice_rows(
        &self,
        field: &str,
        label: &str,
        c: &Choices,
        width: f32,
        framed: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let active = (!c.visible.is_empty()).then_some(c.active);
        // A group's head is a child of the list too.
        let child = active.map(|i| c.item(i));
        let color = self.project_color(None);
        let mut list = div()
            .id("choices")
            .role(Role::ListBox)
            .aria_label(label.to_owned())
            .a11y_synthetic_children(move |builder| {
                let list = builder.parent_node();
                if let Some(&option) = child.and_then(|i| list.children().get(i)) {
                    list.set_active_descendant(option);
                }
            })
            .occlude()
            .w(px(width))
            // A picker shows 8 rows at most.
            .max_h(px(if framed { 320. } else { 8. * 32. }))
            .flex()
            .flex_col()
            .track_scroll(&c.scroll)
            .overflow_y_scroll()
            .when(framed, |d| {
                d.rounded(px(8.))
                    .bg(rgb(t.bg_panel))
                    .border_1()
                    .border_color(rgb(t.rule_strong))
                    .shadow_md()
            })
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            });
        if c.visible.is_empty() {
            list = list.child(div().p(px(12.)).child(tr("switcher.noMatch")));
        }
        for (i, &row) in c.visible.iter().enumerate() {
            let r = &c.rows[row];
            if c.heads(i) {
                list = list.child(
                    div()
                        .h(px(26.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .px(px(10.))
                        .text_size(px(11.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(t.text_3))
                        .child(r.group.clone()),
                );
            }
            let face = r
                .face
                .as_deref()
                .map(|owner| self.face((owner != "grand").then_some(owner), 20.))
                .or_else(|| self.row_mark(r.mark.as_ref()));
            let marked = face.is_some();
            let id = field.to_owned();
            let view = cx.entity();
            let pick = id.clone();
            let hover = id.clone();
            let name = match &r.count {
                Some((files, add, del)) => format!("{} {files} +{add} −{del}", r.label),
                None => format!("{} {}", r.label, r.hint),
            };
            let quiet = |ink: u32| rgb(crate::theme::mix(ink, t.bg_panel, 0.35));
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
                    .when(!marked, |d| {
                        d.child(div().w(px(14.)).when(r.selected, |d| {
                            d.child(svg().path(icons::path("indicators-check")).size(px(14.)))
                        }))
                    })
                    .children(face)
                    .child(
                        div()
                            .when(!r.mark.is_some(), |d| d.flex_none().max_w(relative(0.7)))
                            .when(r.mark.is_some(), |d| d.flex_shrink(1.))
                            .min_w_0()
                            .truncate()
                            .child(r.label.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            // A long hint ends in an ellipsis; the name keeps its room.
                            .min_w_0()
                            .truncate()
                            .when(!r.mark.is_some(), |d| d.text_right())
                            .text_size(px(12.))
                            .text_color(rgb(t.text_3))
                            .child(r.hint.clone()),
                    )
                    .children(r.state.as_ref().map(|(word, ink)| {
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(rgb(*ink))
                            .child(word.clone())
                    }))
                    .children(r.count.as_ref().map(|(files, add, del)| {
                        div()
                            .flex_none()
                            .flex()
                            .gap(px(4.))
                            .font_family("JetBrains Mono")
                            .text_size(px(11.))
                            .child(div().text_color(rgb(t.text_3)).child(files.clone()))
                            .child(div().text_color(quiet(t.ok)).child(format!("+{add}")))
                            .child(div().text_color(quiet(t.error)).child(format!("−{del}")))
                    }))
                    // A row with a face has its check after the name.
                    .when(marked && r.selected, |d| {
                        d.child(
                            svg()
                                .path(icons::path("indicators-check"))
                                .size(px(14.))
                                .flex_none()
                                .text_color(rgb(t.text_2)),
                        )
                    })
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

    /// A project mark or an agent glyph at the size of a row's lead.
    fn row_mark(&self, mark: Option<&RowMark>) -> Option<AnyElement> {
        match mark? {
            RowMark::Project(name) => self.project_mark(name, 16.),
            RowMark::Agent { agent, command } => {
                Some(self.agent_glyph(agent, command.as_deref(), 14.))
            }
        }
    }

    /// A project's letters in its color, in a square of `size`.
    pub(crate) fn project_mark(&self, name: &str, size: f32) -> Option<AnyElement> {
        let p = self.projects.iter().find(|p| p.name == name)?;
        let pc = self.project_color(Some(p));
        Some(
            div()
                .size(px(size))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .bg(rgba_of(pc, 0.14))
                .font_family("JetBrains Mono")
                .font_weight(gpui::FontWeight::BOLD)
                .text_size(px(size / 2.))
                .text_color(rgb(pc))
                .child(p.short.clone())
                .into_any_element(),
        )
    }

    /// A picker: a Kit Combobox whose trigger shows the pick, and whose Popup
    /// has a search field over the list. Type to search, the arrows move the
    /// lit row, Enter picks it and Esc closes. The keys go back to the trigger.
    pub(crate) fn pick_box(
        &self,
        field: &str,
        label: &str,
        search: &str,
        pick: Pick,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let Some(slot) = self.inputs.get(field) else {
            return div().into_any_element();
        };
        let Some(kit) = &slot.kit else {
            return div().into_any_element();
        };
        let open = slot.choices.is_some() && pick.front;
        let id = field.to_owned();
        let toggle = move |this: &mut Self, open: bool, cx: &mut Context<Self>| {
            if open {
                this.show_choices(&id);
            } else {
                this.close_choices(&id);
            }
            cx.notify();
        };
        let trigger = div()
            .id(SharedString::from(format!("pick-trigger:{field}")))
            .size_full()
            .relative()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(9.))
            .pr(px(10.))
            .rounded(px(6.))
            .bg(rgba_of(t.text, 0.06))
            .border_1()
            .border_color(rgb(if open || pick.lit { t.text_3 } else { t.rule }))
            .text_size(px(13.))
            .when(!pick.disabled, |d| {
                let toggle = toggle.clone();
                d.cursor_pointer()
                    .hover(|s| s.bg(t.btn_fill()))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        toggle(this, !open, cx);
                    }))
            })
            .when(pick.disabled, |d| d.opacity(0.6))
            .children(pick.mark)
            .children(pick.lead)
            .child(
                div()
                    .flex_shrink(1.)
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(if pick.empty { t.text_3 } else { t.text }))
                    .child(pick.value.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(rgb(t.text_3))
                    .child(pick.hint.clone()),
            )
            .child(
                svg()
                    .path(icons::path("chevron"))
                    .size(px(14.))
                    .flex_none()
                    .text_color(rgb(t.text_3)),
            );
        let label_text = label.to_owned();
        let popup = Popup::new(SharedString::from(format!("options:{field}")), trigger)
            .size_full()
            .when_some(slot.choices.as_ref().filter(|_| open), |popup, c| {
                let search_row = div()
                    .h(px(36.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .child(
                        svg()
                            .path(icons::path("search"))
                            .size(px(14.))
                            .flex_none()
                            .text_color(rgb(t.text_3)),
                    )
                    .child(
                        self.field_editor(
                            field,
                            Look {
                                mono: false,
                                size: 13.,
                                medium: false,
                            },
                            t.text,
                            search,
                            cx,
                        )
                        .flex_1()
                        // In a dialog the Kit input's Enter and Escape stop at the
                        // field: the dialog's picker keys take them, as in a Settings row.
                        .when(crate::task_dialog::picks(field), |d| {
                            d.capture_action(cx.listener(|this, a: &Enter, window, cx| {
                                let m = gpui::Modifiers { control: a.secondary && !cfg!(target_os = "macos"), platform: a.secondary && cfg!(target_os = "macos"), ..Default::default() };
                                this.input_own_key_with("enter", m, window, cx);
                            }))
                            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                                this.input_own_key_with("escape", gpui::Modifiers::default(), window, cx);
                            }))
                        }),
                    );
                popup.content(
                    div()
                        .mt(px(4.))
                        .w(px(pick.width))
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .rounded(px(8.))
                        .bg(rgb(t.bg_panel))
                        .border_1()
                        .border_color(rgb(t.rule_strong))
                        .shadow_md()
                        .child(search_row)
                        .child(self.choice_rows(field, &label_text, c, pick.width - 2., false, cx)),
                )
            });
        let change = cx.entity();
        let confirm = cx.entity();
        let id = field.to_owned();
        let pick_id = id.clone();
        Combobox::new(SharedString::from(format!("pick:{field}")))
            .size_full()
            .open(open)
            .disabled(pick.disabled)
            .focus_handle(&pick.handle)
            .content_focus_handle(&kit.handle(cx))
            .accessibility_label(label.to_owned())
            .accessibility_value(pick.value)
            .on_open_change(move |open, _, cx| {
                change.update(cx, |this, cx| toggle(this, open, cx))
            })
            .on_confirm(move |_, cx| {
                confirm.update(cx, |this, cx| {
                    if this.inputs.get(&pick_id).is_some_and(|s| s.choices.is_some()) {
                        this.choose_option(&pick_id, None, cx);
                    } else {
                        this.show_choices(&pick_id);
                        cx.notify();
                    }
                })
            })
            .child(popup)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(label: &str, hint: &str, group: &str, search_only: bool) -> OptionRow {
        OptionRow {
            label: label.into(),
            value: label.into(),
            hint: hint.into(),
            group: group.into(),
            search_only,
            ..Default::default()
        }
    }

    /// A picker opens on its groups. Typed text searches every name, not the
    /// grey text, and shows each choice once.
    #[test]
    fn a_picker_searches_names_once_each() {
        let rows = vec![
            row("docs-site", "~/code/docs-site", "Current", false),
            row("acme-web", "~/code/acme-web", "Recent", false),
            row("web-fonts", "~/code/web-fonts", "Projects", true),
            row("acme-web", "~/code/acme-web", "Projects", true),
        ];
        assert_eq!(pick_visible(&rows, ""), vec![0, 1]);
        assert_eq!(pick_visible(&rows, "web"), vec![1, 2]);
        assert_eq!(pick_visible(&rows, "code"), Vec::<usize>::new());
    }
}
