//! The window's text fields. Each field is a GPUI Kit Base input: the Kit
//! owns the text, the caret, the selection, the mouse, the clipboard, undo
//! and the IME. This module names the fields, gives each its Skiff look, and
//! sends Enter, Escape, Tab and a blur to the field's owner. The palette's
//! query, a row's rename and every Settings field are fields here.
use gpui::{
    AnyElement, App, AppContext, Context, Div, Entity, FocusHandle, Focusable, Font, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, Keystroke, Modifiers, MouseButton,
    ParentElement, Pixels, Point, RenderOnce, SharedString, Stateful, Styled, Subscription, Window,
    base::input::{
        IndentInline, Input, InputEditorStyle, InputEvent, InputState, MoveDown, MoveUp,
        OutdentInline, Textarea, TextareaState,
    },
    div, font,
    prelude::FluentBuilder,
    px, rgb,
};

use crate::Workspace;

mod combo;
mod labels;
pub(crate) use combo::{Inline, OptionRow, Pick, RowMark, ZONE};

const COUNT: &str = "set.schedules.count";

/// The values a schedule's number field steps through. An empty list: each
/// whole number from 1. `None`: not a number field.
fn stepped(key: &str) -> Option<&'static [i64]> {
    const DAYS: [i64; 28] = [
        1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25,
        26, 27, 28,
    ];
    match key {
        COUNT => Some(&[]),
        "set.schedules.minutes" => Some(&[5, 10, 15, 20, 30]),
        "set.schedules.hours" => Some(&[1, 2, 3, 4, 6, 8, 12]),
        "set.schedules.monthday" => Some(&DAYS),
        _ => None,
    }
}

/// The palette's query and the name of the row in rename.
pub const PALETTE: &str = "palette";
pub const RENAME: &str = "rename";

/// How a field's text is drawn.
#[derive(Clone, Copy, PartialEq)]
pub struct Look {
    pub mono: bool,
    pub size: f32,
    pub medium: bool,
}

impl Look {
    pub fn face(&self) -> Font {
        let mut f = font(if self.mono { "JetBrains Mono" } else { "Inter" });
        if self.medium {
            f.weight = FontWeight::MEDIUM;
        }
        f
    }

    pub fn line_height(&self) -> f32 {
        (self.size * 1.4).round()
    }
}

/// The Kit's state of one field: one line, or lines.
#[derive(Clone)]
enum Kit {
    Line(Entity<InputState>),
    Area(Entity<TextareaState>),
}

impl Kit {
    fn handle(&self, cx: &App) -> FocusHandle {
        match self {
            Kit::Line(e) => e.focus_handle(cx),
            Kit::Area(e) => e.focus_handle(cx),
        }
    }

    fn value(&self, cx: &App) -> String {
        match self {
            Kit::Line(e) => e.read(cx).value().to_string(),
            Kit::Area(e) => e.read(cx).value().to_string(),
        }
    }

    fn holds(&self, at: Point<Pixels>, cx: &App) -> bool {
        match self {
            Kit::Line(e) => e.read(cx).input_bounds().contains(&at),
            Kit::Area(e) => e.read(cx).input_bounds().contains(&at),
        }
    }
}

/// Where the caret goes when the app writes a field's text.
#[derive(Clone, Copy, PartialEq)]
enum Caret {
    /// After the text. In a field of lines: before it.
    Rest,
    /// The whole text selected: the next typed character replaces it.
    All,
}

/// One named field. `text` follows the Kit's text, for readers that have no
/// window. `put`: the app wrote `text`, and the next frame gives it to the Kit.
pub struct Slot {
    text: String,
    multiline: bool,
    kit: Option<Kit>,
    events: Option<Subscription>,
    put: Option<Caret>,
    choices: Option<combo::Choices>,
}

impl Workspace {
    fn input_write(&mut self, key: &str, text: &str, multiline: bool, caret: Caret) {
        match self.inputs.get_mut(key) {
            Some(slot) if slot.multiline == multiline => {
                slot.text = text.to_owned();
                slot.put = Some(caret);
            }
            _ => {
                self.inputs.insert(
                    key.to_owned(),
                    Slot {
                        text: text.to_owned(),
                        multiline,
                        kit: None,
                        events: None,
                        put: Some(caret),
                        choices: None,
                    },
                );
            }
        }
    }

    /// A field takes the keys, with the caret after `text`.
    pub fn input_open(&mut self, key: &str, text: &str) {
        self.input_write(key, text, false, Caret::Rest);
        self.input_focus = Some(key.to_owned());
    }

    /// A field takes the keys, with `text` selected.
    pub fn input_open_selected(&mut self, key: &str, text: &str) {
        self.input_write(key, text, false, Caret::All);
        self.input_focus = Some(key.to_owned());
    }

    /// Writes a one-line field's text, also while it has the keys.
    pub fn input_put(&mut self, key: &str, text: &str) {
        self.input_write(key, text, false, Caret::Rest);
    }

    /// Makes a field's text, when the field does not have the keys.
    pub fn input_set(&mut self, key: &str, text: &str, multiline: bool) {
        if self.input_focus.as_deref() == Some(key) {
            return;
        }
        let same = self
            .inputs
            .get(key)
            .is_some_and(|s| s.text == text && s.multiline == multiline);
        if !same {
            self.input_write(key, text, multiline, Caret::Rest);
        }
    }

    pub fn input_text(&self, key: &str) -> &str {
        self.inputs.get(key).map_or("", |s| s.text.as_str())
    }

    /// The field takes no edit now: a schedule that saves, or a task that sends.
    pub(crate) fn field_locked(&self, key: &str) -> bool {
        self.schedule_input_disabled(key) || self.task_field_locked(key)
    }

    pub(crate) fn schedule_input_disabled(&self, key: &str) -> bool {
        key.starts_with("set.schedules.") && self.ledger.editor.making()
    }

    /// The field's list of choices is open.
    pub(crate) fn choices_open(&self, key: &str) -> bool {
        self.inputs.get(key).is_some_and(|s| s.choices.is_some())
    }

    pub fn input_focused(&self, key: &str) -> bool {
        self.input_focus.as_deref() == Some(key)
    }

    /// A Host password lives only in the masked editor until submission.
    pub(crate) fn host_secret(&self, cx: &App) -> String {
        self.inputs
            .get(crate::prompt::FIELD)
            .and_then(|s| s.kit.as_ref())
            .map(|k| k.value(cx))
            .unwrap_or_default()
    }

    /// The field goes, with its text.
    pub fn input_drop(&mut self, key: &str) {
        self.inputs.remove(key);
    }

    /// Forget fields: a page that goes takes its fields with it.
    pub fn inputs_clear(&mut self, prefix: &str) {
        self.inputs.retain(|k, _| !k.starts_with(prefix));
        if self
            .input_focus
            .as_deref()
            .is_some_and(|k| k.starts_with(prefix))
        {
            self.input_focus = None;
        }
    }

    /// Before each frame: every field has its Kit state, the text the app
    /// wrote is in it, and the window's focus is on the field with the keys.
    /// When no field has them, the window's focus is on a control of the
    /// open dialog or of Settings, else on the window.
    pub fn inputs_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.prompt.is_none() && self.inputs.contains_key(crate::prompt::FIELD) {
            self.inputs_clear(crate::prompt::FIELD);
        }
        // A page change can take focus without going through input_commit.
        if let Some(field) = self.inputs.iter().find_map(|(key, slot)| {
            (slot.choices.is_some() && !self.input_focused(key)).then(|| key.clone())
        }) {
            self.close_choices(&field);
        }
        self.sync_zone();
        let stale: Vec<String> = self
            .inputs
            .iter()
            .filter(|(_, s)| s.kit.is_none() || s.put.is_some())
            .map(|(k, _)| k.clone())
            .collect();
        let mut made: Vec<String> = Vec::new();
        for key in stale {
            let label = self.field_label(&key, "");
            let Some(slot) = self.inputs.get_mut(&key) else {
                continue;
            };
            if slot.kit.is_none() {
                let own = key.clone();
                let (kit, events) = if slot.multiline {
                    let e = cx.new(|cx| {
                        let mut state = TextareaState::new(window, cx)
                            .soft_wrap(key == crate::settings::schedules::K_TEXT || key == crate::task_dialog::K_TEXT)
                            .auto_grow(1, 1000)
                            .context_menu(false);
                        state.set_accessibility(labels::metadata(&key, label, "", true, false));
                        state
                    });
                    let sub = cx.subscribe_in(
                        &e,
                        window,
                        move |this, _, event: &InputEvent, window, cx| {
                            this.input_event(&own, event, window, cx)
                        },
                    );
                    (Kit::Area(e), sub)
                } else {
                    let secret = key == crate::prompt::FIELD
                        && matches!(
                            self.prompt.as_ref().map(|p| &p.ask),
                            Some(crate::prompt::Ask::HostSecret(..))
                        );
                    let e = cx.new(|cx| {
                        let mut state = InputState::new(window, cx)
                            .masked(secret)
                            .context_menu(false);
                        if stepped(&key).is_some() {
                            // Keep the exact draft for schedule validation. The default
                            // numeric mask would clamp invalid text on blur.
                            state = state
                                .min(1.)
                                .step(1.)
                                .mask_pattern(gpui::base::input::MaskPattern::None);
                        }
                        state.set_accessibility(labels::metadata(&key, label, "", false, secret));
                        state
                    });
                    let sub = cx.subscribe_in(
                        &e,
                        window,
                        move |this, _, event: &InputEvent, window, cx| {
                            this.input_event(&own, event, window, cx)
                        },
                    );
                    (Kit::Line(e), sub)
                };
                slot.kit = Some(kit);
                slot.events = Some(events);
                made.push(key.clone());
            }
            if let Some(caret) = slot.put.take() {
                let text = slot.text.clone();
                match slot.kit.clone() {
                    Some(Kit::Line(e)) => e.update(cx, |state, cx| {
                        state.set_value(text, window, cx);
                        if caret == Caret::All {
                            state.select_all(window, cx);
                        }
                    }),
                    Some(Kit::Area(e)) => e.update(cx, |state, cx| {
                        state.set_value(text, window, cx);
                    }),
                    None => {}
                }
            }
        }
        // A pending save can disable a field before the previous frame loses focus.
        if self
            .input_focus
            .as_deref()
            .is_some_and(|key| self.field_locked(key))
        {
            self.input_focus = None;
        }
        // A press or Tab put the window's focus on a field since the last
        // frame: that field has the keys, and the one before it ends its edit.
        let real = self
            .inputs
            .iter()
            .find(|(_, s)| {
                s.kit
                    .as_ref()
                    .is_some_and(|k| k.handle(cx).is_focused(window))
            })
            .filter(|(key, _)| !self.field_locked(key))
            .map(|(k, _)| k.clone());
        let was = std::mem::replace(&mut self.input_real, real.clone());
        let tabbed = std::mem::take(&mut self.input_tabbed);
        if real != was {
            match &real {
                Some(key) if self.input_focus.as_ref() != Some(key) => {
                    self.input_blur(window, cx);
                    self.input_focus = real.clone();
                    // Tab came to the field: its text is selected. In
                    // Settings the Kit's own Tab brings the focus.
                    let tabbed = tabbed || key.starts_with("set.") && self.stops_tabbed();
                    if tabbed {
                        self.kbd = true;
                    }
                    if tabbed
                        && let Some(Kit::Line(e)) = self.inputs.get(key).and_then(|s| s.kit.clone())
                    {
                        e.update(cx, |state, cx| state.select_all(window, cx));
                    }
                }
                // The focus left the field with the keys: its edit ends. The
                // palette closes from its own ground.
                None if was == self.input_focus
                    && was.as_deref() != Some(PALETTE)
                    && !was.as_ref().is_some_and(|k| made.contains(k)) =>
                {
                    self.input_blur(window, cx);
                }
                _ => {}
            }
        }
        // The app gave or took the keys: the window's focus follows.
        let field = self
            .input_focus
            .as_ref()
            .and_then(|k| self.inputs.get(k))
            .and_then(|s| s.kit.clone());
        match field {
            Some(kit) => {
                let handle = kit.handle(cx);
                if !handle.is_focused(window) {
                    handle.focus(window, cx);
                    self.input_real = self.input_focus.clone();
                    // Tab came to the field: its text is selected when the
                    // field has the focus, at the next frame.
                    if tabbed {
                        self.input_tabbed = true;
                        window.on_next_frame(|window, _| window.refresh());
                    }
                } else if tabbed && let Kit::Line(e) = kit {
                    e.update(cx, |state, cx| state.select_all(window, cx));
                }
            }
            None => self.focus_sync(window, cx),
        }
    }

    /// No field has the keys: the window's focus goes where the top layer
    /// has it. A menu, the palette and the update badge take their keys from
    /// the window. A dialog, the F1 sheet, About and Settings keep the focus
    /// on their own controls.
    fn focus_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sheet = self.info_sheet();
        let over = self.ctx.is_some()
            || self.bar.is_some()
            || self.palette.is_some()
            || self.info.is_some() && !sheet;
        let dialog = sheet
            || self.confirm.is_some()
            || self.prompt.is_some()
            || self.color.is_some()
            || self.opacity.is_some()
            || self.editing.is_some()
            || self.task_dialog.is_some()
            || self.theme_pick.is_some()
            || self.avatar.is_some()
            || self.images.is_some();
        if dialog && !over {
            // A picker of Send task… closed: its trigger takes the keys back.
            if let Some(name) = self.task_dialog.as_mut().and_then(|d| d.refocus.take()) {
                window.focus(&crate::prompt::stop(name, cx), cx);
                self.input_real = None;
                return;
            }
            // A press on the dialog's ground took the keys from its field,
            // and the window's focus is still in it: the field keeps them.
            if let Some(key) = self.input_real.clone() {
                self.input_focus = Some(key);
                return;
            }
            // The focus stays on a control of the dialog. A control that is
            // gone, or one of Settings under the dialog, gives it to the window.
            if self.focus.contains_focused(window, cx) && !self.stops_focused(window) {
                return;
            }
        } else if !over
            && ((self.hosts.panel || self.settings.is_none()) && self.hosts_focus_sync(window, cx)
                || !self.hosts.panel && self.schedule_clock_sync(window)
                || self.schedule_focus_sync(window, cx))
        {
            self.input_real = None;
            return;
        } else if self.settings.is_some() && !over {
            self.input_real = None;
            return self.stops_sync(window, cx);
        }
        if let Some(handle) = self.menu_focus(cx) {
            window.focus(handle, cx);
            self.input_real = None;
            return;
        }
        if !self.focus.is_focused(window) {
            window.focus(&self.focus, cx);
        }
        self.input_real = None;
    }

    /// What the Kit reports of a field.
    fn input_event(
        &mut self,
        key: &str,
        event: &InputEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                let Some(slot) = self.inputs.get_mut(key) else {
                    return;
                };
                if key == crate::prompt::FIELD
                    && let Some(p) = &mut self.prompt
                    && matches!(p.ask, crate::prompt::Ask::HostSecret(..))
                {
                    p.error = None;
                    return cx.notify();
                }
                if let Some(kit) = &slot.kit {
                    slot.text = kit.value(cx);
                }
                self.input_changed(key, cx);
            }
            // The frame's sync follows the focus, and Enter comes as a key.
            _ => return,
        }
        cx.notify();
    }

    /// The field with the keys gives them up and keeps its text.
    pub fn input_blur(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(key) = self.input_focus.clone() {
            self.input_commit(&key, false, window, cx);
        }
    }

    /// Enter, Tab or a press elsewhere: the field's text goes to its owner.
    fn input_commit(
        &mut self,
        key: &str,
        by_key: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_choices(key);
        self.input_focus = None;
        match key {
            ZONE => {}
            PALETTE => self.palette_key("enter", window, cx),
            RENAME => self.finish_rename(true),
            // A dialog's field keeps the keys on Enter, which runs the
            // dialog. A press on another control of the dialog takes them.
            crate::prompt::FIELD => {
                if by_key {
                    self.input_focus = Some(key.to_owned());
                    self.prompt_submit(cx);
                }
            }
            crate::prompt::HEX => {
                if by_key {
                    self.color_submit(cx);
                }
            }
            crate::workspace::NAME => {
                if by_key {
                    self.input_focus = Some(key.to_owned());
                    self.submit_editing();
                }
            }
            // The search filters the rows. Enter in it does nothing.
            crate::workspace::SEARCH => {
                if by_key {
                    self.input_focus = Some(key.to_owned());
                }
            }
            crate::fleet::NAME => self.name_fleet_done(true, !by_key, cx),
            // The find bar stays open without the keys.
            crate::find::FIELD => {}
            // Send task…: the fields keep their text until the send.
            k if crate::task_dialog::owns(k) => {}
            // Enter in the theme dialog's search does nothing.
            crate::theme_picker::FIELD => {
                if by_key {
                    self.input_focus = Some(key.to_owned());
                }
            }
            _ => {
                let text = self.input_text(key).to_owned();
                self.settings_commit(key, &text, by_key, cx);
            }
        }
    }

    /// Escape: the field drops what was typed.
    fn input_cancel(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input_focus = None;
        match key {
            PALETTE => self.palette_key("escape", window, cx),
            RENAME => self.finish_rename(false),
            crate::prompt::FIELD => self.close_prompt(),
            crate::prompt::HEX => self.close_color(),
            crate::workspace::NAME | crate::workspace::SEARCH => self.close_editing(),
            crate::fleet::NAME => self.name_fleet_done(false, false, cx),
            crate::find::FIELD => self.close_find(),
            k if crate::task_dialog::owns(k) => self.close_task_dialog(),
            crate::theme_picker::FIELD => self.close_theme_pick(window, cx),
            _ => self.settings_cancel(key, cx),
        }
    }

    /// The field's text changed: a list that follows it draws again.
    fn input_changed(&mut self, key: &str, cx: &mut Context<Self>) {
        match key {
            PALETTE => {
                if let Some(p) = &mut self.palette {
                    p.active = 0;
                }
            }
            RENAME => {}
            crate::prompt::FIELD => {
                self.prompt_typed();
                self.pick_filter(cx);
            }
            crate::prompt::HEX => self.color_typed(),
            crate::workspace::NAME => {
                if let Some(e) = &mut self.editing {
                    e.error = None;
                }
            }
            crate::workspace::SEARCH => {}
            crate::fleet::NAME => {
                if let Some((_, fault)) = &mut self.naming_fleet {
                    *fault = None;
                }
            }
            _ if combo::filters(key) => self.filter_choices(key),
            crate::task_dialog::K_TEXT => self.task_edited(),
            crate::find::FIELD => self.find_step(false),
            crate::theme_picker::FIELD => self.theme_pick_typed(),
            _ => self.settings_typed(key, cx),
        }
    }

    /// A key the Kit left to the window while a field has the keys: Enter in
    /// a one-line field, Escape, Tab, and list keys. Return false to let the
    /// field handle the key.
    pub fn input_key(
        &mut self,
        key: &str,
        m: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(name) = self.input_focus.clone() else {
            return false;
        };
        // The palette's list takes the arrows and Enter.
        if name == PALETTE && matches!(key, "up" | "down") {
            self.palette_key(key, window, cx);
            return true;
        }
        // The query is the palette's one stop: Tab stays in it.
        if name == PALETTE && key == "tab" {
            return true;
        }
        let multiline = self.inputs.get(&name).is_some_and(|s| s.multiline);
        let bare = !m.control && !m.alt && !m.platform;
        if stepped(&name).is_some() && matches!(key, "up" | "down" | "pageup" | "pagedown") {
            return false;
        }
        if self.choice_key(&name, key, m, cx) {
            return true;
        }
        let paged = self.settings.is_some() && name.starts_with("set.");
        match key {
            "enter" if !multiline => self.input_commit(&name, true, window, cx),
            "escape" => self.input_cancel(&name, window, cx),
            "tab" if !paged
                && (name.starts_with("set.schedules.") || name == crate::ledger::K_WORKTREE) =>
            {
                self.input_commit(&name, true, window, cx);
                self.series_tab_from(&name, m.shift);
            }
            // In Settings, Tab and Shift+Tab go to the next or previous
            // stop of the page, and Up and Down leave a one-line field for
            // the control over or under it.
            "tab" if paged => {
                self.input_commit(&name, true, window, cx);
                self.settings_key(if m.shift { "shift-tab" } else { "tab" }, cx);
            }
            "up" | "down" if paged && !multiline && bare && !m.shift => {
                if self.stops_leads(key) {
                    self.input_commit(&name, false, window, cx);
                    self.settings_key(key, cx);
                }
            }
            // Tab and Shift+Tab: the next or previous field, with its text selected.
            "tab" => {
                self.input_commit(&name, true, window, cx);
                self.input_tabbed = true;
                if m.shift {
                    window.focus_prev(cx);
                } else {
                    window.focus_next(cx);
                }
            }
            _ => return false,
        }
        true
    }

    /// A key the Kit binds in a field, which the window has first: Tab in
    /// every field, and Up and Down in a one-line field, for the list under it.
    fn input_own_key(
        &mut self,
        key: &str,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modifiers = Modifiers {
            shift,
            ..Default::default()
        };
        self.input_own_key_with(key, modifiers, window, cx);
    }

    /// [`Self::input_own_key`] with these modifiers held.
    pub(crate) fn input_own_key_with(
        &mut self,
        key: &str,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = Keystroke {
            modifiers,
            key: key.to_owned(),
            key_char: None,
        };
        let event = KeyDownEvent {
            keystroke,
            is_held: false,
            prefer_character_input: false,
        };
        self.key(&event, window, cx);
        cx.stop_propagation();
        cx.notify();
    }

    /// A press outside the field with the keys ends its edit, as a blur does.
    pub fn input_press_away(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self.input_focus.clone() else {
            return;
        };
        // The palette closes from its own ground.
        if key == PALETTE || self.choice_contains(&key, at) {
            return;
        }
        // The native picker may be cancelled. Leave the draft untouched.
        if self.browse_contains(&key, at) {
            self.close_choices(&key);
            self.input_focus = None;
            cx.notify();
            return;
        }
        let inside = self
            .inputs
            .get(&key)
            .and_then(|s| s.kit.as_ref())
            .is_some_and(|k| k.holds(at, cx));
        if !inside {
            self.input_blur(window, cx);
            cx.notify();
        }
    }

    /// The field `key` as an element, clipped to its box. `hint` shows while
    /// the field is empty.
    pub fn input_el(
        &self,
        key: &str,
        look: Look,
        ink: u32,
        hint: &str,
        _: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        self.field_editor(key, look, ink, hint, cx)
    }

    fn field_editor(
        &self,
        key: &str,
        look: Look,
        ink: u32,
        hint: &str,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = self.tokens;
        let slot = self.inputs.get(key);
        let multiline = slot.is_some_and(|s| s.multiline);
        let lines = slot.map_or(1, |s| s.text.matches('\n').count() + 1);
        let height = look.line_height() * if multiline { lines as f32 } else { 1. };
        let style = InputEditorStyle {
            foreground: rgb(ink).into(),
            muted_foreground: rgb(t.text_dim).into(),
            selection: t.input_selection(),
            caret: rgb(t.text).into(),
            ..Default::default()
        };
        div()
            .id(SharedString::from(format!("input:{key}")))
            .flex_1()
            .min_w_0()
            .when(key != crate::settings::schedules::K_TEXT && key != crate::task_dialog::K_TEXT, |d| {
                d.h(px(height))
            })
            .overflow_hidden()
            .text_size(px(look.size))
            .line_height(px(look.line_height()))
            .text_color(rgb(ink))
            .when(look.mono, |d| d.font_family("JetBrains Mono"))
            .when(look.medium, |d| d.font_weight(FontWeight::MEDIUM))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                this.input_own_key("tab", false, window, cx)
            }))
            .capture_action(cx.listener(|this, _: &OutdentInline, window, cx| {
                this.input_own_key("tab", true, window, cx)
            }))
            .when(!multiline && stepped(key).is_none(), |d| {
                d.capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                    this.input_own_key("up", false, window, cx)
                }))
                .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                    this.input_own_key("down", false, window, cx)
                }))
            })
            // A press in a field is the field's: the row under it does not take it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(slot.and_then(|s| s.kit.clone()).map(|kit| KitField {
                kit,
                disabled: self.field_locked(key),
                label: self.field_label(key, hint),
                key: key.to_owned(),
                style,
                hint: hint.to_owned().into(),
            }))
    }
}

/// A field's Kit input with Skiff's colors and hint.
#[derive(IntoElement)]
struct KitField {
    disabled: bool,
    key: String,
    label: String,
    kit: Kit,
    style: InputEditorStyle,
    hint: SharedString,
}

impl RenderOnce for KitField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (style, hint) = (self.style, self.hint);
        let ink = (self.key != COUNT).then_some(style.muted_foreground);
        let el: AnyElement = match self.kit {
            Kit::Line(e) => {
                e.update(cx, |state, cx| {
                    state.set_accessibility(labels::metadata(
                        &self.key,
                        self.label.clone(),
                        &hint,
                        false,
                        state.presentation().is_masked(),
                    ));
                    state.set_disabled(self.disabled, cx);
                    state.set_editor_style(style);
                    if state.presentation().placeholder() != &hint {
                        state.set_placeholder(hint, window, cx);
                    }
                });
                if let Some(values) = stepped(&self.key) {
                    number_editor(e, self.label, self.disabled, values, ink)
                } else {
                    Input::new(&e).into_any_element()
                }
            }
            Kit::Area(e) => {
                e.update(cx, |state, cx| {
                    state.set_accessibility(labels::metadata(
                        &self.key, self.label, &hint, true, false,
                    ));
                    state.set_disabled(self.disabled, cx);
                    state.set_editor_style(style);
                    if state.presentation().placeholder() != &hint {
                        state.set_placeholder(hint, window, cx);
                    }
                });
                Textarea::new(&e).into_any_element()
            }
        };
        el
    }
}

/// A schedule's number in a Kit NumberInput. `ink`: the color of the step
/// buttons, for a field that shows them.
fn number_editor(
    editor: Entity<InputState>,
    label: String,
    disabled: bool,
    values: &'static [i64],
    ink: Option<gpui::Hsla>,
) -> AnyElement {
    use gpui::base::{Button, NumberInput, StepAction};
    let button = move |b: Button, sign: &'static str| {
        b.w(px(20.))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .cursor_pointer()
            .when_some(ink, |b, ink| b.text_color(ink))
            .child(sign)
    };
    NumberInput::new(&editor)
        .disabled(disabled)
        .size_full()
        .stepper(ink.is_some())
        .decrement_button(move |b| button(b, "−"))
        .increment_button(move |b| button(b, "+"))
        .accessibility_label(label)
        .input(Input::new(&editor))
        // Kit calls this once per step, including ten times for a page key.
        // Keep the document in i64 even above the exact range of f64.
        .on_step(move |action, window, cx| {
            editor.update(cx, |state, cx| {
                let text = state.value();
                let current = if text.trim().is_empty() {
                    0
                } else if let Ok(n) = text.trim().parse::<i64>() {
                    n
                } else {
                    return;
                };
                let up = matches!(action, StepAction::Increment);
                let next = if values.is_empty() {
                    if up {
                        current.saturating_add(1)
                    } else {
                        current.saturating_sub(1)
                    }
                    .max(1)
                } else if up {
                    values.iter().copied().find(|v| *v > current).unwrap_or(current)
                } else {
                    values.iter().rev().copied().find(|v| *v < current).unwrap_or(current)
                };
                if next != current {
                    state.replace_all(next.to_string(), window, cx);
                }
            });
        })
        .into_any_element()
}
