use super::{Keys, Workspace};
use crate::side::groups::ROW as SKIPPER_GROUP;
use alacritty_terminal::{grid::Scroll, term::TermMode};
use gpui::{
    AppContext, Bounds, ClipboardItem, Context, EntityInputHandler, KeyDownEvent, Keystroke, Pixels, Point,
    UTF16Selection, Window,
};
use skiff_core::group::SplitDir;
use std::{ops::Range, time::Instant};

#[derive(Clone, Copy)]
pub(crate) enum InputStart {
    Key(Instant),
    Text(Instant),
}

/// The key context of the window's own element.
pub const CONTEXT: &str = "Skiff";

gpui::actions!(skiff, [TabKey, TabBackKey]);

/// GPUI Kit binds Tab at its root, and a binding takes the key before a key
/// listener has it. These bindings are nearer to the focus than the root, so
/// the window sees Tab first.
pub fn bind_keys(cx: &mut gpui::App) {
    // Kit binds Command+Shift+Arrow to text selection before keydown.
    // Only take the live action keys owned by the focused screen.
    if cfg!(target_os = "macos") {
        cx.intercept_keystrokes(|event, window, cx| {
            if !event.keystroke.modifiers.platform {
                return;
            }
            let Some(root) = window.root::<gpui::base::Root>().flatten() else {
                return;
            };
            let Ok(view) = root.read(cx).view().clone().downcast::<Workspace>() else {
                return;
            };
            let Some(field) = view.read(cx).input_focus.as_deref() else {
                return;
            };
            let e = KeyDownEvent {
                keystroke: event.keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            };
            let Some(action) = crate::keys::action_for(&e) else {
                return;
            };
            if crate::keys::field_action(field, action) {
                view.update(cx, |this, cx| this.key(&e, window, cx));
            }
        })
        .detach();
    }
    cx.bind_keys([
        gpui::KeyBinding::new("tab", TabKey, Some(CONTEXT)),
        gpui::KeyBinding::new("shift-tab", TabBackKey, Some(CONTEXT)),
    ]);
}

pub struct ZoomBadge {
    pub pane: Option<String>,
    pub text: String,
    // Replacing the badge cancels its timeout.
    _timeout: gpui::Task<()>,
}

impl Workspace {
    /// Tab or Shift+Tab. With the keys on the window itself, Tab is a key as
    /// any other: the terminal, a menu, the palette or the F1 sheet has it.
    /// With the keys on a control, the Kit moves them to the next stop.
    pub fn tab_key(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) {
            return cx.propagate();
        }
        let mut keystroke = Keystroke {
            key: "tab".to_owned(),
            ..Keystroke::default()
        };
        keystroke.modifiers.shift = back;
        let event = KeyDownEvent {
            keystroke,
            is_held: false,
            prefer_character_input: false,
        };
        self.dispatched_key(&event, window, cx);
    }

    pub(crate) fn type_bytes(&mut self, bytes: Vec<u8>, paste: bool, cx: &mut Context<Self>) {
        self.submit_bytes(bytes, paste, None, cx);
    }

    fn submit_bytes(
        &mut self,
        bytes: Vec<u8>,
        paste: bool,
        start: Option<InputStart>,
        cx: &mut Context<Self>,
    ) {
        if self.hosts.down || self.daemon_blocks_input() {
            return;
        }
        let Some(i) = self.active_index() else { return };
        let s = &mut self.screens[i];
        if s.exited || bytes.is_empty() {
            return;
        }
        // listen_host redraws visible output. Input alone paints no glyphs.
        let selected = s.term.selection.take().is_some();
        let scrolled = s.term.grid().display_offset() != 0;
        if scrolled {
            s.term.scroll_display(Scroll::Bottom);
        }
        let sent = self.latency.running().then(std::time::Instant::now);
        if let Err(e) =
            self.connection
                .client
                .keys_now(&s.info.id, bytes, paste)
        {
            self.error = Some(e.to_string());
            return cx.notify();
        }
        if let Some(at) = sent {
            self.latency.sent(self.hosts.generation, &s.info.id, at, start);
        }
        // An image paste also starts a visual signal in the pane.
        if selected || scrolled || paste {
            cx.notify();
        }
    }

    pub fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Synthesized field actions have no corresponding terminal dispatch.
        self.route_key(e, None, window, cx);
    }

    pub fn dispatched_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let start = self.latency.take_dispatch().map(InputStart::Key);
        self.route_key(e, start, window, cx);
    }

    fn route_key(
        &mut self,
        e: &KeyDownEvent,
        start: Option<InputStart>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.daemon_key(e, cx) {
            cx.stop_propagation();
            return;
        }
        // Windows flags AltGr and dead keys before it delivers the text.
        // Let the platform finish composition before interpreting Ctrl+Alt.
        if e.prefer_character_input && self.terminal_accepts_text() {
            return;
        }
        // The keymap: a key the person set is its action's default keydown
        // from here on. The default key of an action that moved is no app
        // key: the terminal can have it.
        let set;
        let pressed = if self.bar.is_some() || self.ctx.is_some() {
            crate::keys::Pressed::Same
        } else {
            crate::keys::pressed(e)
        };
        let mut page = None;
        let e = match pressed {
            crate::keys::Pressed::Same => e,
            crate::keys::Pressed::Page(tab) => {
                page = Some(tab);
                e
            }
            crate::keys::Pressed::Action(default) => {
                set = default;
                &set
            }
            crate::keys::Pressed::Free => {
                let over = self.terminal_covered();
                if !over && self.keys == Keys::Terminal {
                    if !self.terminal_key(&e.keystroke, start, cx) {
                        return;
                    }
                } else if !over && self.keys == Keys::Peek {
                    self.peek_key(&e.keystroke.key, &e.keystroke, cx);
                    cx.notify();
                }
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
        };
        let k = &e.keystroke;
        let m = k.modifiers;
        let key = k.key.to_ascii_lowercase();
        let shortcut = crate::keys::shortcut(&key, m);
        let list_key = shortcut && (!cfg!(target_os = "macos") || !m.alt);
        if key == "escape" && self.cancel_skipper_drag() {
            window.prevent_default();
            cx.stop_propagation();
            return cx.notify();
        }
        // Esc cancels a row in the air: nothing moves.
        if key == "escape" && cx.has_active_drag() {
            cx.stop_active_drag(window);
            self.tree_drop = None;
            cx.notify();
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        // Focus lines show only while the keyboard is in use.
        if matches!(
            key.as_str(),
            "tab" | "up" | "down" | "left" | "right" | "f6" | "home" | "end"
        ) {
            self.kbd = true;
        }
        // Escape closes the open Hosts panel.
        if self.hosts_key(&key, cx) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        // An open menu of the menu bar takes every key.
        let bare = !m.control && !m.alt && !m.platform && !m.shift;
        if self.bar.is_some()
            || key == "f10" && bare && self.bar_free() && !cfg!(target_os = "macos")
        {
            if self.bar.is_some() {
                self.bar_key(&key, &crate::keys::event_label(e), window, cx);
            } else {
                // F10 opens the menus, as in the desktop app.
                self.bar_open(None, true, window, cx);
            }
            cx.notify();
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        // What is open over the window keeps the keys until it closes.
        if self.confirm.is_some() {
            self.confirm_key(&key, window, cx);
        } else if let Some(menu) = &self.ctx {
            // A list that filters takes a typed character as text.
            let typed = key.chars().count() == 1 && !m.control && !m.alt && !m.platform;
            if menu.filter && typed {
                return;
            }
            self.ctx_key(&key, &crate::keys::event_label(e), window, cx);
        } else if self.prompt.is_some()
            || self.color.is_some()
            || self.opacity.is_some()
            || self.editing.is_some()
        {
            if !self.prompt_key(&key, m, window, cx) {
                return;
            }
        } else if self.avatar.is_some() {
            self.avatar_key(&key);
        } else if self.theme_pick.is_some() {
            // The theme dialog: its cards have the arrows, and its search takes the rest.
            if !self.theme_pick_key(&key, m, window, cx) {
                return;
            }
        } else if self.info.is_some() {
            // The F1 sheet: Esc or F1 closes it, and its search takes the rest.
            if !self.info_key(&key, m, window, cx) && !self.input_key(&key, m, window, cx) {
                return;
            }
        } else if self.images.is_some() {
            // The Files dialog: its gallery has the keys, and its search takes the rest.
            if !self.images_key(&key, m, window, cx) {
                return;
            }
        } else if let Some(tab) = page
            && self.palette.is_none()
            && (self.input_focus.is_none() || self.settings.is_some() || self.mission.open)
            && (!self.mission.open || tab == crate::settings::Tab::Usage)
        {
            self.run(crate::ui::Act::SettingsTab(tab), window, cx);
        } else if cfg!(target_os = "macos") && shortcut && key == "q"
            && (self.mission.open || self.settings.is_some())
        {
            cx.quit();
        } else if cfg!(target_os = "macos") && self.input_focus.is_some()
            && shortcut && matches!(key.as_str(), "c" | "v")
        {
            self.app_key(&key, window, cx);
        } else if self.mission.open && !crate::mission::passes(&key, m, shortcut) {
            // Mission control holds the keys, on the board and in its search.
            if !self.mission_key(e, &key, shortcut, window, cx) {
                return;
            }
        } else if self.find_key(&key, m, shortcut) {
            // The find bar's field has the keys: Enter, Shift+Enter and Esc are its own.
        } else if self.palette.is_some() && list_key && key == "p" {
            self.toggle_palette();
        } else if self.settings.is_some() && shortcut && !m.alt && matches!(key.as_str(), "c" | "v")
        {
            self.app_key(&key, window, cx);
        } else if cfg!(target_os = "macos") && self.settings.is_some()
            && list_key && matches!(key.as_str(), "," | "<")
        {
            self.close_settings(window, cx);
        } else if self.settings_field_key(&key, list_key, window, cx) {
            // A key of Settings itself, while one of its fields has the keys.
        } else if self.input_focus.is_some() {
            // A field has the keys: the palette's query, a row's name or a Settings field.
            if !self.input_key(&key, m, window, cx) {
                // A typed character goes to the field as text.
                return;
            }
        } else if self.settings.is_some() {
            // Settings holds the keys: Esc and its own key close it, and
            // Ctrl+Shift+Up and Down step its pages.
            if key == "escape" && (self.esc_sessions() || self.esc_files()) {
                // The selected rows of the Sessions page or the selected files went.
            } else if self.mod_sessions(&key, m, cx) {
                // A list key of the Sessions page with Shift or Ctrl.
            } else if self.files_key(&key, m, window, cx) {
                // The gallery of the Files page has its own keys.
            } else if key == "escape"
                || !cfg!(target_os = "macos") && m.control && matches!(key.as_str(), "," | "<")
            {
                self.close_settings(window, cx);
            } else if list_key && matches!(key.as_str(), "up" | "down") {
                self.step_tab(key == "up", window, cx);
            } else if list_key && key == "left" {
                // Back to the page's tab, and into the page, as in the tree.
                self.stops_to_tab();
            } else if list_key && key == "right" {
                self.stops_enter();
            } else if !m.control && !m.alt && !m.platform {
                let key = if key == "tab" && m.shift {
                    "shift-tab"
                } else {
                    key.as_str()
                };
                self.settings_key(key, cx);
            }
        } else {
            return self.plain_key(e, &key, shortcut, start, window, cx);
        }
        cx.notify();
        window.prevent_default();
        cx.stop_propagation();
    }

    /// A field of Settings has the keys: Esc closes Settings, and the page
    /// keys work as on a button. The field saves first. Esc in an Open with
    /// field puts its text back. False: the key is the field's.
    fn settings_field_key(
        &mut self,
        key: &str,
        shortcut: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(field) = self.input_focus.as_deref() else {
            return false;
        };
        if self.settings.is_none() || !field.starts_with("set.") {
            return false;
        }
        let keeps_esc = field.starts_with("set.open.");
        match key {
            // Esc clears the selected files first, as from the gallery.
            "escape" if self.esc_files() => {}
            "escape" if !keeps_esc => self.close_settings(window, cx),
            "up" | "down" if shortcut => self.step_tab(key == "up", window, cx),
            "left" if shortcut => {
                self.input_blur(window, cx);
                self.stops_to_tab();
            }
            "right" if shortcut => {
                self.input_blur(window, cx);
                self.stops_enter();
            }
            _ => return false,
        }
        true
    }

    fn terminal_key(
        &mut self,
        k: &Keystroke,
        start: Option<InputStart>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(i) = self.active_index() else {
            return true;
        };
        // terminalRuntime.ts overrides xterm only in panes. Peek keeps ^H.
        if k.key == "backspace"
            && k.modifiers.control
            && !k.modifiers.alt
            && !k.modifiers.shift
            && !k.modifiers.platform
        {
            self.submit_bytes(vec![0x17], false, start, cx);
            return true;
        }
        if page(&mut self.screens[i], k) {
            cx.notify();
            return true;
        }
        let app_cursor = self.screens[i].term.mode().contains(TermMode::APP_CURSOR);
        let Some(bytes) = encode(k, app_cursor) else {
            // X11 calls replace_text_in_range only if keydown propagates.
            // Keep unbound control chords out of the text input handler.
            let m = k.modifiers;
            // Option types layout characters on macOS (xterm macOptionIsMeta off).
            return m.control || m.platform || (m.alt && !cfg!(target_os = "macos"));
        };
        self.submit_bytes(bytes, false, start, cx);
        true
    }

    /// A key with nothing open over the window.
    fn plain_key(
        &mut self,
        e: &KeyDownEvent,
        key: &str,
        shortcut: bool,
        start: Option<InputStart>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let k = &e.keystroke;
        let m = k.modifiers;
        let key = key.to_owned();
        // Terminal input schedules its own redraw only for local changes.
        let mut redraw = true;
        let plain = !m.control && !m.alt && !m.platform;
        if key == "f1" && plain && !m.shift {
            self.open_info(crate::menubar::Info::Keys);
        } else if key == "menu" && plain
            || key == "f10" && m.shift && !m.control && (!cfg!(target_os = "macos") || plain)
        {
            // The Menu key and Shift+F10: the menu of the highlighted row.
            self.row_menu_key();
        } else if let Some((step, app)) = crate::keys::font_key(e) {
            self.font_key(step, app, cx);
        } else if key == "f6" && !m.control && !m.alt && !m.platform {
            self.cycle_region();
        } else if (!cfg!(target_os = "macos") && m.control || shortcut) && !m.alt && key == "<" {
            // Ctrl+Shift+comma, when Shift changes the key's character.
            self.open_settings(cx);
        } else if let Some(n) = project_digit(&key, m) {
            if self.skippers_view {
                self.pick_skipper(n, cx);
            } else {
                self.pick_project(n);
            }
        } else if cfg!(target_os = "macos") && shortcut && !m.shift && !m.alt
            && matches!(key.as_str(), "c" | "v" | "q")
        {
            self.app_key(&key, window, cx);
        } else if shortcut && m.shift {
            match (m.alt, key.as_str()) {
                (
                    false,
                    "t" | "o" | "j" | "d" | "s" | "e" | "w" | "enter" | "up" | "down" | "left"
                    | "right" | "home" | "c" | "v" | "p" | "r" | "k" | "," | "<" | "q" | "m" | "b"
                    | "l" | "n" | "z" | "y" | "i" | "g" | "h" | "x" | "f" | "pageup" | "pagedown"
                    | "a",
                ) => self.app_key(&key, window, cx),
                // The Ledger's own key: fold the panel, or open it.
                (true, "l") => self.app_key("ledger", window, cx),
                // File › Files…
                (true, "f") => self.app_key("images", window, cx),
                // Maximize shows one pane: the pane keys do nothing.
                (true, "left" | "right" | "up" | "down") if self.maximized.is_some() => {}
                (true, "left" | "right" | "up" | "down") => self.focus_beside(&key, window),
                // The side panel's two views: the tree and the Skippers list.
                (true, "s") => self.set_skippers_view(!self.skippers_view),
                _ if self.keys == Keys::Terminal => {
                    self.terminal_key(k, start, cx);
                    redraw = false;
                }
                _ if self.keys == Keys::Peek => {
                    self.peek_key(&key, k, cx);
                }
                _ => return,
            }
        } else {
            match self.keys.clone() {
                Keys::Slot(slot) => {
                    if !self.slot_key(&slot, &key, m.shift, window) {
                        return;
                    }
                }
                // A key the row does not use stays free for the text it types.
                Keys::Tree => {
                    if !self.tree_key(&key, k, start, cx) {
                        return;
                    }
                }
                Keys::Peek => {
                    if !self.peek_key(&key, k, cx) {
                        return;
                    }
                }
                Keys::Children => {
                    if plain {
                        self.child_list_key(&key);
                    }
                }
                Keys::Ledger => {
                    if !self.ledger_key(&key, m.shift, window, cx) {
                        return;
                    }
                }
                Keys::Terminal => {
                    if !self.terminal_key(k, start, cx) {
                        return;
                    }
                    redraw = false;
                }
            }
        }
        if redraw {
            cx.notify();
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    /// Move within the displayed layout without opening a daemon group
    /// or replacing a Skipper's child split.
    pub(crate) fn focus_pane_key(&mut self, id: &str) {
        if self.hosts.down || self.find(id).is_none() {
            return;
        }
        self.select(id);
        self.current = Some(format!("session:{id}"));
        self.keys = Keys::Terminal;
        self.kbd = true;
        if self.skippers_view && !self.modes_on() {
            self.hosts.skippers.groups.clear_picks();
            if let Some(i) = self.list_index()
                && self.current.as_ref() == Some(&self.hosts.navigation[i].1)
            {
                self.reveal_skipper(i);
            }
        }
    }

    /// Ctrl+Alt+Shift+Arrow uses the same rectangles as the renderer.
    /// A resized pane can have a nearer diagonal than its actual neighbor.
    fn focus_beside(&mut self, key: &str, window: &Window) {
        if self.hosts.down
            || self.hosts.background
            || self.peek_on()
            || self.maximized.is_some()
            || self.current_skipper_group().is_some() && !self.skipper_head_shown()
        {
            return;
        }
        let Some(layout) = self
            .shown_group()
            .map(|g| g.layout.clone())
            .or_else(|| self.skipper_group_layout())
            .or_else(|| self.ledger_split())
        else {
            return;
        };
        let Some(active) = self.active.as_deref() else {
            return;
        };
        let area = self.pane_bounds(window);
        let rect = |id: &str| crate::drag::region_bounds(&layout, id, area).map(|(_, r)| r);
        let Some(origin) = rect(active) else { return };
        let horizontal = matches!(key, "left" | "right");
        let next = layout
            .sessions()
            .into_iter()
            .filter(|id| id != active && self.find(id).is_some())
            .filter_map(|id| {
                let r = rect(&id)?;
                let gap = match key {
                    "left" => origin.left() - r.right(),
                    "right" => r.left() - origin.right(),
                    "up" => origin.top() - r.bottom(),
                    "down" => r.top() - origin.bottom(),
                    _ => return None,
                };
                let (overlap, offset) = if horizontal {
                    (
                        origin.bottom().min(r.bottom()) - origin.top().max(r.top()),
                        (origin.center().y - r.center().y).abs(),
                    )
                } else {
                    (
                        origin.right().min(r.right()) - origin.left().max(r.left()),
                        (origin.center().x - r.center().x).abs(),
                    )
                };
                // Skip empty Tree slots. Prefer the closest edge and the
                // largest shared span, then the best aligned center.
                (gap >= gpui::px(0.) && overlap > gpui::px(0.))
                    .then_some(((gap, -overlap, offset), id))
            })
            .min_by_key(|(rank, _)| *rank);
        if let Some((_, id)) = next {
            self.focus_pane_key(&id);
        }
    }

    /// A head or a stopped Skipper has no terminal of its own.
    pub(crate) fn skipper_row_blocks_paste(&self) -> bool {
        self.skippers_view
            && self.keys == Keys::Tree
            && self.settings.is_none()
            && !self
                .current
                .as_deref()
                .and_then(|row| row.strip_prefix("session:"))
                .is_some_and(|id| self.active.as_deref() == Some(id))
    }

    fn navigation_index(&self, key: &str) -> Option<usize> {
        self.hosts
            .navigation
            .iter()
            .position(|(route, row)| *route == self.hosts.generation && row == key)
    }

    fn list_index(&self) -> Option<usize> {
        self.current.as_deref().and_then(|row| self.navigation_index(row))
            .or_else(|| self.focused_skipper_index())
    }

    /// A child has its owner's list stop. A folded member still has a
    /// stop if pinned. Otherwise navigation resumes from the group head.
    fn focused_skipper_index(&self) -> Option<usize> {
        if !self.skippers_view {
            return None;
        }
        let owner = self.active_skipper_owner()?;
        self.navigation_index(&format!("session:{owner}"))
            .or_else(|| {
                let group = self.skipper_member_group(owner)?;
                self.navigation_index(&format!("{SKIPPER_GROUP}{}", group.id))
            })
    }

    fn reveal_skipper(&self, index: usize) {
        if let Some(&i) = self.hosts.skippers.navigation.get(index) {
            self.tree_selection.reveal.set(false);
            self.hosts.skippers.scroll.scroll_to_item(i);
        } else {
            self.tree_selection.reveal.set(true);
        }
    }

    /// F6 and Shift+F6: the tree's current row, then the terminal.
    fn cycle_region(&mut self) {
        if self.modes_on() {
            return;
        }
        if self.keys == Keys::Tree {
            // A preview covers the panes: it takes the keys, not a pane.
            if self.peek_on() {
                self.keys = Keys::Peek;
            } else if let Some(id) = self.current_skipper_group().map(str::to_owned) {
                self.land_skipper_group(&id, true);
            } else if self.active_index().is_some() {
                self.resume_session_row();
                self.keys = Keys::Terminal;
            }
        } else {
            if self.skippers_view
                && let Some(i) = self.list_index()
            {
                self.current = Some(self.hosts.navigation[i].1.clone());
                self.reveal_skipper(i);
            } else if self.current.is_none() {
                self.current = self.rows.borrow().first().cloned();
            }
            if self.current.is_some() {
                self.keys = Keys::Tree;
            }
        }
    }

    /// The path of the current row of Files or Changes, and whether it is a file.
    fn row_path(&self) -> Option<(std::path::PathBuf, bool)> {
        let row = self.current.as_deref()?;
        let path = row
            .strip_prefix("change:")
            .or_else(|| row.strip_prefix("file:"))?;
        let path = std::path::PathBuf::from(path);
        let file = if self.remote() {
            !matches!(
                self.previews.borrow().get(row),
                Some(crate::peek::Preview::Folder(_))
            )
        } else {
            !path.is_dir()
        };
        Some((path, file))
    }

    /// The file of the current row: a file row, or a changed file that is on disk.
    pub fn row_file(&self) -> Option<std::path::PathBuf> {
        let row = self.current.as_deref()?;
        let path = row.strip_prefix("change:").or_else(|| {
            matches!(
                self.previews.borrow().get(row),
                Some(crate::peek::Preview::File(_))
            )
            .then(|| row.strip_prefix("file:"))
            .flatten()
        })?;
        let path = std::path::PathBuf::from(path);
        (!self.remote() && path.is_file()).then_some(path)
    }

    /// Space, Left and Right on the current row: `open` sets it, none flips it.
    pub fn fold_current(&mut self, open: Option<bool>, cx: &mut Context<Self>) {
        let Some(row) = self.current.clone() else {
            return;
        };
        if row.starts_with("changes:") {
            self.changes_toggle(&row, open);
        } else if row.starts_with("files:") || row.starts_with("file:") {
            if self.foldable.borrow().contains(&row) {
                self.files_toggle(&row, open, cx);
            }
        } else if self.foldable.borrow().contains(&row) {
            let now = !self.folds.contains(&row);
            if open.unwrap_or(!now) {
                self.folds.remove(&row);
            } else {
                self.folds.insert(row);
            }
        }
    }

    /// A key while the tree's current row has the keys, as the list handler
    /// of keyboard.ts. A project row opens and folds. A session row keeps
    /// the keys until a key the list does not use: that key moves them to
    /// the terminal, which gets the key too.
    fn tree_key(
        &mut self,
        key: &str,
        k: &Keystroke,
        start: Option<InputStart>,
        cx: &mut Context<Self>,
    ) -> bool {
        // Report the same missing agent as the desktop without starting Admiral.
        if self.hosts.down {
            if key == "enter"
                && self.current.as_deref() == Some(crate::side::AGENT_KEY)
                && self.admiral_choice().is_none()
            {
                self.error = Some(crate::i18n::tr("skiffAgent.noAgent").into());
            }
            return true;
        }
        let m = k.modifiers;
        let row = self.current.clone().unwrap_or_default();
        let plain = !m.control && !m.alt && !m.platform && !m.shift;
        if self.skipper_group_key(key, plain) {
            return true;
        }
        if !m.control && !m.alt && !m.platform && self.selection_key(key, &row, m.shift) {
            return true;
        }
        let listed = row.starts_with("session:") || row.starts_with("group:");
        if key == "f2" && plain && listed {
            // F2 renames the row in place, as in a file manager.
            self.rename_key();
            return true;
        }
        if matches!(key, "delete" | "backspace")
            && !m.control
            && !m.alt
            && !m.platform
            && !self.skippers_view
            && self.tree_selection.is_empty()
            && let Some(name) = row.strip_prefix("project:")
        {
            if !self
                .hosts
                .navigation
                .iter()
                .any(|(route, key)| *route == self.hosts.generation && key == &row)
            {
                return true;
            }
            self.project_close_menu(name, gpui::point(gpui::px(36.), gpui::px(200.)));
            return true;
        }
        // A row of Changes or Files, and a worktree's row: Enter goes into the
        // preview, Shift+Enter opens the file itself, Space, Left and Right
        // open or close the row.
        let previewed = self.previews.borrow().contains_key(&row);
        if previewed || !listed && !row.starts_with("project:") && self.foldable.borrow().contains(&row) {
            let bare = !m.control && !m.alt && !m.platform;
            match key {
                "enter" if bare && m.shift => {
                    if let Some(path) = self.row_file() {
                        self.open_path(path, cx);
                    }
                }
                "enter" if plain && previewed => self.enter_preview(cx),
                "enter" | "space" if plain => self.fold_current(None, cx),
                "right" if plain => self.fold_current(Some(true), cx),
                "left" if plain => self.fold_current(Some(false), cx),
                "escape" if plain => self.close_preview(),
                _ => {}
            }
            return true;
        }
        if self.skippers_view && row.starts_with("pin:") {
            if key == "enter" && let Some(pin) = self.skipper_without_session(&row) {
                self.open_skipper_row(&pin, cx);
            }
            return true;
        }
        if row == crate::side::AGENT_KEY {
            // The Skiff agent's row with no session: Enter starts it, as a click does.
            if key == "enter" {
                self.start_admiral();
            }
        } else if row.starts_with("project:") {
            if !self.foldable.borrow().contains(&row) {
                return true;
            }
            let open = !self.folds.contains(&row);
            let want = match key {
                "enter" | "space" => !open,
                "right" => true,
                "left" => false,
                _ => return true,
            };
            if want {
                self.folds.remove(&row);
            } else {
                self.folds.insert(row);
            }
        } else if let Some(gid) = row.strip_prefix("group:") {
            if plain {
                match key {
                    "enter" => self.show_group(gid),
                    "space" => self.fold_current(None, cx),
                    "left" | "right" => self.fold_current(Some(key == "right"), cx),
                    _ => {}
                }
            }
        } else if let Some(id) = row.strip_prefix("session:") {
            if self.skippers_view && plain && key == "enter"
                && self.skipper_member_group(id).is_some()
            {
                self.land_on(&row);
                return true;
            }
            if self.active.as_deref() != Some(id) {
                if key == "enter" {
                    self.tree_selection = Default::default();
                    self.show_session(&id.to_owned());
                }
                return true;
            }
            // Enter opens the row, and this row is open.
            if key == "enter" {
                return true;
            }
            if m.alt || m.platform {
                return false;
            }
            let arrow = matches!(key, "up" | "down" | "left" | "right") && !m.control && !m.shift;
            let control = m.control && key.len() == 1 && key.as_bytes()[0].is_ascii_alphabetic();
            if key == "escape" {
                self.keys = Keys::Terminal;
            } else if arrow || control {
                let Some(active) = self.active_index() else {
                    return true;
                };
                let app_cursor = self.screens[active]
                    .term
                    .mode()
                    .contains(TermMode::APP_CURSOR);
                if let Some(bytes) = encode(k, app_cursor) {
                    self.keys = Keys::Terminal;
                    self.submit_bytes(bytes, false, start, cx);
                }
            } else {
                return false;
            }
        }
        true
    }
}

/// Resolve each key on the current Host before stepping through the full list.
fn skipper_start(
    rows: &[(u64, String)],
    route: u64,
    current: Option<&str>,
    remembered: impl FnOnce() -> Option<String>,
    focused: impl FnOnce() -> Option<usize>,
) -> usize {
    let index = |key: &str| rows.iter().position(|(r, row)| *r == route && row == key);
    current.and_then(index)
        .or_else(|| remembered().as_deref().and_then(index))
        .or_else(focused)
        .unwrap_or(0)
}

/// The tree, Skippers list and Mission control share the same number keys.
/// GPUI can consume Shift when a digit becomes a symbol on Linux.
pub(crate) fn project_digit(key: &str, m: gpui::Modifiers) -> Option<usize> {
    let c = key.chars().next().filter(|_| key.len() == 1)?;
    let shifted = "!@#$%^&*(".find(c);
    let pressed = if cfg!(target_os = "macos") {
        m.platform && m.alt && !m.shift && !m.control
    } else {
        m.control && !m.alt && !m.platform && (m.shift || shifted.is_some())
    };
    if !pressed {
        return None;
    }
    "123456789".find(c).or(shifted).map(|i| i + 1)
}

impl Workspace {
    /// The app keys of the desktop keymap that this client has.
    pub fn app_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        // A native Edit command belongs to the focused field, even over a terminal.
        if self.input_focus.is_some() && (cfg!(target_os = "macos") || self.settings.is_some())
            && matches!(key, "c" | "v")
        {
            if key == "c" {
                window.dispatch_action(Box::new(gpui::base::input::Copy), cx);
            } else {
                window.dispatch_action(Box::new(gpui::base::input::Paste), cx);
            }
            return cx.notify();
        }
        if self.settings.is_some() {
            if matches!(key, "up" | "down") {
                self.step_tab(key == "up", window, cx);
            }
            return cx.notify();
        }
        // The Ledger takes its own key, the child keys, and the list keys while it has the keys.
        // Mission control gives the action keys its own meaning while it is open.
        if self.mission_app_key(key, window, cx) {
            return cx.notify();
        }
        // From a group head, List Back returns to its pane. From the
        // pane the same action still enters Tasks or Schedules.
        if key == "right"
            && self.keys == Keys::Tree
            && !self.modes_on()
            && let Some(id) = self.current_skipper_group().map(str::to_owned)
        {
            self.land_skipper_group(&id, true);
            return cx.notify();
        }
        if self.ledger_app_key(key, window, cx) {
            return cx.notify();
        }
        let at = gpui::point(gpui::px(300.), gpui::px(56.));
        // `modeGate`: while a mode hides the tree, Up and Down step the view's
        // panes, the tree keys and the split keys of maximize do nothing, and a
        // key whose menu opens at a tree row brings the chrome back first.
        if self.modes_on() {
            match key {
                "up" | "down" => {
                    self.step_pane(key == "up");
                    return cx.notify();
                }
                "left" | "right" | "home" => return,
                "d" | "s" if self.maximized.is_some() => return,
                "t" | "o" => self.leave_modes(),
                _ => {}
            }
        } else if matches!(key, "e" | "enter") {
            // `modeKeyBlocked`: a mode needs a session row. Focus mode takes a group row too.
            let row = self.current.as_deref().unwrap_or("session:");
            let ok = row.starts_with("session:")
                || key == "e" && (row.starts_with("group:") || self.skipper_head_shown());
            if !ok {
                return;
            }
        }
        match key {
            "e" => {
                if self.skipper_head_shown()
                    && let Some(active) = self.active.clone()
                {
                    self.focus_pane_key(&active);
                }
                self.toggle_focus_mode();
            }
            "enter" => self.toggle_maximize(),
            // Close pane closes a preview on screen.
            "w" if self.peek_on() => self.close_preview(),
            // In a Skipper group, Close pane takes the Skipper out of the group.
            "w" if self.skipper_ungroup_key() => {}
            "w" => self.close_key(),
            // New session: the + menu of the current row's worktree, else the focused pane's.
            "t" => {
                if let Some((cwd, title, project)) = self.target_worktree() {
                    match project {
                        Some(name) => {
                            let sidebar = self.tree_scroll.bounds();
                            let fallback = gpui::point(sidebar.right(), sidebar.top());
                            self.tree_launch(&name, cwd, title, fallback);
                        }
                        // A folder of no project: its start choices, with no Skipper.
                        None => {
                            let entries = self.launch_items(
                                0,
                                |a| crate::ui::Act::StartCwd(cwd.clone(), a),
                                false,
                            );
                            self.open_ctx(title, entries, at, self.project_color(None));
                        }
                    }
                }
            }
            "o" => self.add_project_menu(at, cx),
            "j" => {
                self.next_attention(true);
                self.keys = Keys::Terminal;
            }
            // Add pane right… and below…: the list of what to start comes first.
            "d" | "s" => {
                let dir = if key == "d" {
                    SplitDir::Row
                } else {
                    SplitDir::Col
                };
                if let Some(id) = self.active.clone().filter(|a| self.shown_ids().contains(a)) {
                    self.run(crate::ui::Act::SplitMenu(id, dir), window, cx);
                }
            }
            // Copy works in the peek's command too.
            "c" if self.peek_on() => {
                if let Some(text) = self.peek_selection() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
            }
            "c" => {
                if let Some(i) = self.active_index()
                    && let Some(text) = self.screens[i].selected_text().filter(|text| !text.is_empty())
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    self.show_copy_notice(self.screens[i].info.id.clone(), cx);
                }
            }
            "v" if self.skipper_row_blocks_paste() => {}
            "v" => self.paste_clipboard(cx),
            "a" => self.toggle_mission(cx),
            "p" => self.toggle_palette(),
            "f" => self.open_find(),
            "images" => self.toggle_images(window, cx),
            "x" => self.theme_key(window, cx),
            "m" => self.row_menu_key(),
            // New worktree in the highlighted project.
            "n" => {
                if let Some(name) = self.key_project() {
                    self.new_worktree(&name, cx);
                }
            }
            // The project's rows show its changes, or not.
            "g" => {
                if let Some(name) = self.key_project() {
                    self.toggle_changes(&name, cx);
                }
            }
            // The project's rows show its files, or not.
            "h" => {
                if let Some(name) = self.key_project() {
                    self.toggle_files(&name, cx);
                }
            }
            // The highlighted file or folder: its place in the file manager, and its path.
            "z" | "y" if self.row_path().is_some() => {
                if let Some((path, file)) = self.row_path() {
                    let act = match (key, file) {
                        ("z", true) => crate::ui::Act::RevealFile(path),
                        ("z", false) => crate::ui::Act::Reveal(path),
                        _ => crate::ui::Act::CopyPath(path),
                    };
                    self.run(act, window, cx);
                }
            }
            // The project's folder, its path and its color.
            "z" | "y" | "i" => {
                let found = self
                    .key_project()
                    .and_then(|n| self.projects.iter().find(|p| p.name == n))
                    .map(|p| (p.name.clone(), p.path.clone()));
                if let Some((name, path)) = found {
                    let act = match key {
                        "z" => crate::ui::Act::Reveal(path),
                        "y" => crate::ui::Act::CopyPath(path),
                        _ => crate::ui::Act::ProjectColor(name),
                    };
                    self.run(act, window, cx);
                }
            }
            // Back to the last session.
            "b" => {
                if let Some(id) = self.previous.clone().filter(|id| self.find(id).is_some()) {
                    self.show_session(&id);
                    self.keys = Keys::Terminal;
                }
            }
            "l" => self.run(crate::ui::Act::Admiral, window, cx),
            "r" => self.rename_key(),
            "k" => self.end_key(),
            "," | "<" => self.open_settings(cx),
            "q" => cx.quit(),
            "up" | "down" => self.step_list(key == "up"),
            "left" => self.to_project(),
            "right" => self.from_project(),
            "home" => self.to_main_worktree(),
            _ => return,
        }
        cx.notify();
    }

    fn font_id(&self, id: &str) -> String {
        format!("{}:{id}", self.hosts.shown.as_deref().unwrap_or_default())
    }

    pub fn pane_font(&self, id: &str) -> f32 {
        let offset = self.pane_fonts.get(&self.font_id(id)).copied().unwrap_or(0);
        (self.font_px + f32::from(offset)).clamp(8., 28.)
    }

    /// A session row or terminal owns its offset. Every other target changes
    /// the base size, as does an explicit app command anywhere.
    pub fn font_key(&mut self, step: i32, app: bool, cx: &mut Context<Self>) {
        let target = match self.keys {
            Keys::Tree => self
                .current
                .as_deref()
                .and_then(|row| row.strip_prefix("session:")),
            Keys::Terminal => self.active.as_deref(),
            _ => None,
        };
        let pane = target.filter(|_| !app).map(str::to_owned);
        if let Some(id) = pane.as_deref() {
            let key = self.font_id(id);
            let size = (self.pane_font(id) + step as f32).clamp(8., 28.);
            if step == 0 || size == self.font_px {
                self.pane_fonts.remove(&key);
            } else {
                self.pane_fonts.insert(key.clone(), (size - self.font_px) as i8);
            }
            if let Err(e) = crate::store::set_pane_font(&key, self.pane_fonts.get(&key).copied()) {
                self.error = Some(format!("{e:#}"));
            }
        } else {
            self.font_px = if step == 0 {
                crate::screen::FONT_SIZE
            } else {
                (self.font_px + step as f32).clamp(8., 28.)
            };
            if !self.saving_font {
                self.save_font(cx);
            }
        }
        let size = pane
            .as_deref()
            .map_or(self.font_px, |id| self.pane_font(id));
        let percent = (100. * size / crate::screen::FONT_SIZE).round();
        let scope = if pane.is_some() { "" } else { "App " };
        self.zoom_badge = Some(ZoomBadge {
            pane,
            text: format!("{scope}{percent}%"),
            _timeout: cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(1200))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.zoom_badge = None;
                    cx.notify();
                });
            }),
        });
        cx.notify();
    }

    /// A held key can change the size again before the config write finishes.
    fn save_font(&mut self, cx: &mut Context<Self>) {
        self.saving_font = true;
        let px = self.font_px;
        // Tauri restores its cached size when the key is absent, even after a reset.
        let task = cx.background_spawn(async move {
            skiff_core::config::set_font_size(Some(px as u8)).map_err(|e| format!("{e:#}"))
        });
        // A Host disconnect must not leave the app's next font change unsaved.
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.saving_font = false;
                if let Err(e) = result {
                    this.error = Some(e);
                }
                if this.font_px != px {
                    this.save_font(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// `landOn`: a row becomes the current one. A session opens and its
    /// terminal takes the keys. A group opens with its row keeping the keys.
    /// Any other row takes the keys, and the panes stay.
    fn land_on(&mut self, key: &str) {
        self.kbd = true;
        if !self.tree_selection.is_empty() && !self.skippers_view {
            self.current = Some(key.to_owned());
            self.keys = Keys::Tree;
            self.tree_selection.reveal.set(true);
            return;
        }
        if self.skippers_view {
            self.hosts.skippers.groups.clear_picks();
            if let Some(gid) = key.strip_prefix(SKIPPER_GROUP) {
                self.land_skipper_group(gid, false);
                return;
            }
            if let Some(id) = key.strip_prefix("session:") {
                if self.find(id).is_none() {
                    return;
                }
                if self.skipper_member_group(id).is_some() {
                    self.close_preview();
                    self.group = None;
                    self.focus_pane_key(id);
                    return;
                }
            }
        }
        if let Some(id) = key.strip_prefix("session:") {
            self.show_session(&id.to_owned());
            self.keys = Keys::Terminal;
        } else if let Some(gid) = key.strip_prefix("group:") {
            self.show_group(gid);
            // Roving over an empty group keeps Tree shortcuts available.
            // Enter opens the slot picker.
            if matches!(self.keys, Keys::Slot(_)) {
                self.keys = Keys::Tree;
            }
        } else {
            if let Some(name) = key.strip_prefix("project:") {
                self.selected_project = Some(name.to_owned());
            }
            self.current = Some(key.to_owned());
            self.keys = Keys::Tree;
        }
    }

    /// Ctrl+Shift+Up and Down: the previous or next row of the tree, wrapping.
    fn step_list(&mut self, up: bool) {
        let count = self.hosts.navigation.len();
        if count == 0 {
            return;
        }
        let start = if self.skippers_view {
            Some(skipper_start(
                &self.hosts.navigation,
                self.hosts.generation,
                self.current.as_deref(),
                || self.last_skipper.as_ref().map(|pin| self.pin_key(pin)),
                || self.focused_skipper_index(),
            ))
        } else {
            self.list_index()
        };
        let next = match (start, up) {
            (None, true) => count - 1,
            (None, false) => 0,
            (Some(i), true) => (i + count - 1) % count,
            (Some(i), false) => (i + 1) % count,
        };
        let (route, key) = self.hosts.navigation[next].clone();
        // A disconnected Host still has Tree rows. Only the route which
        // supplied this stop may open its session or Skipper group.
        let online = self.focus_route(route);
        if self.hosts.generation == route && (online || !self.skippers_view) {
            self.land_on(&key);
            if !online {
                self.tree_selection.reveal.set(true);
            }
            if self.skippers_view {
                self.reveal_skipper(next);
            }
        }
    }

    /// Ctrl+Shift+Left: the keys go to the current project's row. The panes stay.
    fn to_project(&mut self) {
        if self.skippers_view {
            if self.keys == Keys::Tree
                && self
                    .current
                    .as_deref()
                    .is_none_or(|row| !row.starts_with("session:"))
            {
                return;
            }
            // The Skippers list has group heads in place of project rows.
            if let Some(group) = self
                .active_skipper_owner()
                .and_then(|id| self.skipper_member_group(id))
            {
                let head = format!("{SKIPPER_GROUP}{}", group.id);
                if let Some(i) = self.navigation_index(&head) {
                    self.land_on(&head);
                    self.reveal_skipper(i);
                }
            }
            return;
        }
        // The Skiff agent has no project: its row stays the current one.
        let Some(pi) = self.current_project() else {
            return;
        };
        let key = format!("project:{}", self.projects[pi].name);
        self.land_on(&key);
    }

    /// Ctrl+Shift+Right: from a project row back to the session on screen.
    fn from_project(&mut self) {
        let on_project = self
            .current
            .as_deref()
            .is_some_and(|c| c.starts_with("project:"));
        if self.keys != Keys::Tree || !on_project {
            return;
        }
        if let Some(id) = self.active.clone() {
            self.land_on(&format!("session:{id}"));
        }
    }

    /// Ctrl+Shift+Home: the current project's main worktree becomes the current row.
    fn to_main_worktree(&mut self) {
        let Some(pi) = self.current_project() else {
            return;
        };
        let p = &self.projects[pi];
        let Some(w) = p
            .worktrees
            .iter()
            .find(|w| w.is_main)
            .or(p.worktrees.first())
        else {
            return;
        };
        let key = w.path.display().to_string();
        if self.rows.borrow().contains(&key) {
            self.land_on(&key);
        }
    }

    /// Ctrl+Shift+1 to 9: the project row with that number, counted down the
    /// tree. The panes show its Skipper, else the first line under it. The
    /// keys go to the project row.
    fn pick_project(&mut self, n: usize) {
        let rows = self.rows.borrow().clone();
        let Some(at) = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.starts_with("project:"))
            .nth(n - 1)
            .map(|(i, _)| i)
        else {
            return;
        };
        let key = rows[at].clone();
        self.folds.remove(&key);
        let first = rows[at + 1..]
            .iter()
            .take_while(|r| !r.starts_with("project:"))
            .find(|r| r.starts_with("session:") || r.starts_with("group:"))
            .cloned();
        if let Some(first) = first {
            self.land_on(&first);
        }
        self.land_on(&key);
    }
}

/// Match pasteClean.ts and xterm. Only skiffd adds paste brackets.
pub(crate) fn clean_paste(text: &str) -> Vec<u8> {
    // Removing a nested marker can complete an outer marker.
    let mut clean = String::with_capacity(text.len());
    for c in text.chars() {
        clean.push(c);
        if c == '~' && (clean.ends_with("\x1b[200~") || clean.ends_with("\x1b[201~")) {
            clean.truncate(clean.len() - 6);
        }
    }
    clean.retain(|c| !c.is_control() || matches!(c, '\t' | '\r' | '\n'));
    clean.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
}

pub(crate) fn page(screen: &mut crate::Screen, k: &Keystroke) -> bool {
    if !k.modifiers.shift {
        return false;
    }
    let lines = i32::from(screen.term_size().1) - 1;
    let delta = match k.key.as_str() {
        "pageup" => lines,
        "pagedown" => -lines,
        _ => return false,
    };
    screen.term.scroll_display(Scroll::Delta(delta));
    true
}

// Printable text goes through the platform input handler exactly once.
pub(crate) fn encode(k: &Keystroke, app_cursor: bool) -> Option<Vec<u8>> {
    let m = k.modifiers;
    if m.platform {
        return None;
    }
    let key = k.key.as_str();
    let modifier = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.control as u8;
    let tilde = |n: u8, modified: bool| {
        Some(
            if modified {
                format!("\x1b[{n};{modifier}~")
            } else {
                format!("\x1b[{n}~")
            }
            .into_bytes(),
        )
    };
    if let Some(n) = key.strip_prefix('f').and_then(|v| v.parse::<usize>().ok()) {
        if (1..=4).contains(&n) {
            let end = char::from(b'P' + n as u8 - 1);
            return Some(
                if modifier > 1 {
                    format!("\x1b[1;{modifier}{end}")
                } else {
                    format!("\x1bO{end}")
                }
                .into_bytes(),
            );
        }
        if (5..=12).contains(&n) {
            return tilde([15, 17, 18, 19, 20, 21, 23, 24][n - 5], modifier > 1);
        }
    }
    let code = match key {
        "enter" => "\r",
        "escape" => "\x1b",
        "backspace" if m.control => "\x08",
        "backspace" => "\x7f",
        "tab" => return Some(if m.shift { b"\x1b[Z".to_vec() } else { vec![9] }),
        "insert" => return (!m.shift && !m.control).then(|| b"\x1b[2~".to_vec()),
        "delete" => return tilde(3, modifier > 1),
        "pageup" => return tilde(5, m.control),
        "pagedown" => return tilde(6, m.control),
        "up" | "down" | "left" | "right" | "home" | "end" => {
            let suffix = match key {
                "up" => "A",
                "down" => "B",
                "right" => "C",
                "left" => "D",
                "home" => "H",
                _ => "F",
            };

            let prefix = if modifier > 1 {
                format!("\x1b[1;{modifier}")
            } else if app_cursor {
                "\x1bO".into()
            } else {
                "\x1b[".into()
            };
            return Some(format!("{prefix}{suffix}").into_bytes());
        }
        "space" if m.control => return Some(vec![0]),
        // xterm also provides control codes on layouts without [ \ ] keys.
        "3" | "4" | "5" | "6" | "7" if m.control && !m.alt && !m.shift => {
            return Some(vec![27 + (key.as_bytes()[0] - b'3')]);
        }
        "8" if m.control && !m.alt && !m.shift => return Some(vec![127]),
        // Keep Ctrl+B on the Alt prefix path after platform text handling.
        "b" if m.control && m.alt && !m.shift => "\x02",
        _ if m.control && key.len() == 1 => {
            let c = key.as_bytes()[0].to_ascii_uppercase();
            return (b'@'..=b'_').contains(&c).then_some(vec![c & 31]);
        }
        _ if m.alt && !cfg!(target_os = "macos") && key.len() == 1 => key,
        _ => return None,
    };
    let mut bytes = Vec::new();
    if m.alt {
        bytes.push(27)
    }
    bytes.extend(code.as_bytes());
    Some(bytes)
}

// The PTY owns editing. Expose only uncommitted composition to the IME.
impl EntityInputHandler for Workspace {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let units: Vec<_> = self.marked.encode_utf16().collect();
        let text = String::from_utf16(units.get(r.clone())?).ok()?;
        *actual = Some(r);
        Some(text)
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: if self.marked.is_empty() {
                0..0
            } else {
                self.terminals.marked_selection.clone()
            },
            reversed: false,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.marked.is_empty()).then(|| 0..self.marked.encode_utf16().count())
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if !self.marked.is_empty() {
            self.marked.clear();
            cx.notify();
        }
    }
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // GPUI also delivers IME commits here. Never borrow a prior key's timestamp.
        let start = self.latency.running().then(|| InputStart::Text(Instant::now()));
        // Wayland cancels preedit by replacing the marked range with "".
        // Redraw even when no bytes go to the PTY. Keep the row's keys.
        if !self.marked.is_empty() {
            self.unmark_text(window, cx);
        }
        if text.is_empty() {
            return;
        }
        // An open menu takes no text, and no text passes it.
        if self.confirm.is_some()
            || self.bar.is_some()
            || self.theme_pick.is_some()
            || self.avatar.is_some() && self.color.is_none()
        {
            return;
        }
        // A list that filters takes typed text.
        if let Some(menu) = &mut self.ctx {
            menu.typed(text);
            return cx.notify();
        }
        if !self.terminal_accepts_text() {
            return;
        }
        if self.keys == Keys::Peek {
            self.peek_type(text.as_bytes().to_vec(), false);
            return cx.notify();
        }
        // A session row gives the keys to its pane only on commit.
        if self.keys != Keys::Terminal {
            self.keys = Keys::Terminal;
            cx.notify();
        }
        self.submit_bytes(text.as_bytes().to_vec(), false, start, cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.terminal_accepts_text() {
            self.marked.clear();
            return cx.notify();
        }
        let end = text.encode_utf16().count();
        self.terminals.marked_selection = selection
            .filter(|r| r.start <= r.end && r.end <= end)
            .unwrap_or(end..end);
        self.marked = text.to_owned();
        cx.notify();
    }
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if !self.terminal_accepts_text() {
            return None;
        }
        if self.keys == Keys::Peek {
            return Some(self.tools[self.shown_tool()?].caret);
        }
        Some(self.screens[self.active_index()?].caret)
    }
    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::skipper_start;

    #[test]
    fn skipper_start_uses_the_last_visible_row_on_this_host_before_the_pane() {
        let rows = [
            (1, "session:a".into()),
            (2, "session:b".into()),
            (2, "session:a".into()),
            (2, "session:c".into()),
        ];
        let last = || Some("session:a".to_owned());
        let pane = || Some(1);
        assert_eq!(skipper_start(&rows, 2, Some("session:c"), last, pane), 3);
        assert_eq!(skipper_start(&rows, 2, None, last, pane), 2);
        assert_eq!(skipper_start(&rows, 1, None, last, || None), 0);
        assert_eq!(skipper_start(&rows[..2], 2, None, last, pane), 1);
        assert_eq!(skipper_start(&rows[..2], 2, None, last, || None), 0);
    }
}
