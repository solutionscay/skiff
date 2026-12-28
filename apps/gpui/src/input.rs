use super::{Menu, Workspace};
use alacritty_terminal::{grid::Scroll, term::TermMode};
use gpui::{
    Bounds, ClipboardItem, Context, EntityInputHandler, KeyDownEvent, Keystroke, Pixels, Point,
    UTF16Selection, Window,
};
use skiff_core::{group::SplitDir, protocol::InputOrigin};
use std::ops::Range;

impl Workspace {
    fn type_bytes(&mut self, bytes: Vec<u8>, paste: bool, cx: &mut Context<Self>) {
        let Some(i) = self.active_index() else { return };
        let s = &mut self.screens[i];
        if s.exited || bytes.is_empty() {
            return;
        }
        s.term.selection = None;
        s.term.scroll_display(Scroll::Bottom);
        if let Err(e) =
            self.connection
                .client
                .input_now(&s.info.id, bytes, paste, InputOrigin::Terminal)
        {
            self.error = Some(e.to_string());
        }
        cx.notify();
    }

    pub fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let m = k.modifiers;
        let shortcut = if cfg!(target_os = "macos") {
            m.platform
        } else {
            m.control && m.shift
        };
        let key = k.key.to_ascii_lowercase();
        if self.menu.is_some() && self.menu_key(&key, cx) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        let Some(active) = self.active_index() else {
            if shortcut && m.shift && !m.alt {
                self.app_key(&key, cx);
            }
            return;
        };
        if shortcut && !m.alt && matches!(key.as_str(), "c" | "v") {
            if key == "c" {
                if let Some(text) = self.screens[active].term.selection_to_string() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
            } else if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.type_bytes(text.into_bytes(), true, cx);
            }
        } else if shortcut && m.shift {
            match (m.alt, key.as_str()) {
                (false, "t" | "o" | "j" | "d" | "s" | "e" | "w" | "enter" | "up" | "down") => {
                    self.app_key(&key, cx)
                }
                // Maximize shows one pane: the pane keys do nothing.
                (true, "left" | "right" | "up" | "down") if self.maximized.is_some() => {}
                (true, "left" | "right" | "up" | "down") => {
                    if let Some(g) = self.shown_group() {
                        let ids = g.layout.sessions();
                        let origin = self.screens[active].bounds.center();
                        let next = ids
                            .iter()
                            .filter_map(|id| self.find(id))
                            .filter_map(|i| {
                                let d = self.screens[i].bounds.center() - origin;
                                let (along, across) = match key.as_str() {
                                    "left" => (-d.x, d.y),
                                    "right" => (d.x, d.y),
                                    "up" => (-d.y, d.x),
                                    _ => (d.y, d.x),
                                };
                                (along > gpui::px(0.)).then_some((along + across.abs(), i))
                            })
                            .min_by_key(|&(distance, _)| distance);
                        if let Some((_, i)) = next {
                            let id = self.screens[i].info.id.clone();
                            self.select(&id)
                        }
                    }
                }
                _ => return,
            }
            cx.notify();
        } else {
            let app_cursor = self.screens[active]
                .term
                .mode()
                .contains(TermMode::APP_CURSOR);
            let Some(bytes) = encode(k, app_cursor) else {
                return;
            };
            self.type_bytes(bytes, false, cx);
        }
        window.prevent_default();
        cx.stop_propagation();
    }
}

impl Workspace {
    /// The app keys of the desktop keymap that this client has.
    fn app_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let at = gpui::point(gpui::px(300.), gpui::px(56.));
        // Live mode starts nothing and saves no group.
        if self.live() && matches!(key, "t" | "o" | "d" | "s" | "w") {
            return;
        }
        // `modeGate`: while a mode hides the tree, Up and Down step the view's
        // panes, the split keys do nothing in maximize, and a key whose menu
        // opens at a tree row brings the chrome back first.
        if self.modes_on() {
            match key {
                "up" | "down" => {
                    self.step_pane(key == "up");
                    return cx.notify();
                }
                "d" | "s" if self.maximized.is_some() => return,
                "t" | "o" => self.leave_modes(),
                _ => {}
            }
        } else if matches!(key, "e" | "enter") {
            // `modeKeyBlocked`: a mode needs a session row. Focus mode takes a group row too.
            let row = self.current.as_deref().unwrap_or("session:");
            let ok = row.starts_with("session:") || key == "e" && row.starts_with("group:");
            if !ok {
                return;
            }
        }
        match key {
            "e" => self.toggle_focus_mode(),
            "enter" => self.toggle_maximize(),
            "w" => {
                if let Some(id) = self.active.clone() {
                    self.close_pane(&id);
                }
            }
            // New session: the + menu of the current row's worktree, else the focused pane's.
            "t" => {
                if let Some((cwd, title, project)) = self.target_worktree() {
                    self.open_menu(
                        Menu::Launch {
                            cwd,
                            title,
                            project,
                            split: None,
                        },
                        at,
                    );
                }
            }
            "o" => self.open_menu(Menu::AddProject, at),
            "j" => self.next_attention(true),
            "d" => self.split(SplitDir::Row),
            "s" => self.split(SplitDir::Col),
            "up" | "down" => self.step(key == "up"),
            _ => return,
        }
        cx.notify();
    }

    /// Ctrl+Shift+Up and Down: the previous or next session in tree order.
    fn step(&mut self, up: bool) {
        let order = self.tree_order();
        if order.is_empty() {
            return;
        }
        let at = self
            .active
            .as_ref()
            .and_then(|a| order.iter().position(|id| id == a));
        let next = match (at, up) {
            (None, _) => 0,
            (Some(i), true) => (i + order.len() - 1) % order.len(),
            (Some(i), false) => (i + 1) % order.len(),
        };
        let id = order[next].clone();
        self.show_session(&id);
    }

    /// Sessions in the order the tree lists them.
    fn tree_order(&self) -> Vec<String> {
        let mut keyed: Vec<(usize, usize, usize, String)> = self
            .screens
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let (p, w) = self
                    .session_place(&s.info)
                    .map_or((usize::MAX, 0), |pl| (pl.project, pl.worktree));
                (p, w, i, s.info.id.clone())
            })
            .collect();
        keyed.sort();
        keyed.into_iter().map(|k| k.3).collect()
    }
}

// Printable text goes through the platform input handler exactly once.
fn encode(k: &Keystroke, app_cursor: bool) -> Option<Vec<u8>> {
    let m = k.modifiers;
    if m.platform {
        return None;
    }
    let key = k.key.as_str();
    let code = match key {
        "enter" => "\r",
        "escape" => "\x1b",
        "backspace" => "\x7f",
        "tab" if m.shift => "\x1b[Z",
        "tab" => "\t",
        "insert" => "\x1b[2~",
        "delete" => "\x1b[3~",
        "pageup" => "\x1b[5~",
        "pagedown" => "\x1b[6~",
        "up" | "down" | "left" | "right" | "home" | "end" => {
            let suffix = match key {
                "up" => "A",
                "down" => "B",
                "right" => "C",
                "left" => "D",
                "home" => "H",
                _ => "F",
            };
            let modifier = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.control as u8;
            let prefix = if modifier > 1 {
                format!("\x1b[1;{modifier}")
            } else if app_cursor {
                "\x1bO".into()
            } else {
                "\x1b[".into()
            };
            return Some(format!("{prefix}{suffix}").into_bytes());
        }
        "f1" => "\x1bOP",
        "f2" => "\x1bOQ",
        "f3" => "\x1bOR",
        "f4" => "\x1bOS",
        "f5" => "\x1b[15~",
        "f6" => "\x1b[17~",
        "f7" => "\x1b[18~",
        "f8" => "\x1b[19~",
        "f9" => "\x1b[20~",
        "f10" => "\x1b[21~",
        "f11" => "\x1b[23~",
        "f12" => "\x1b[24~",
        "space" if m.control => return Some(vec![0]),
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
        let end = self.marked.encode_utf16().count();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.marked.is_empty()).then(|| 0..self.marked.encode_utf16().count())
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked.clear();
        cx.notify()
    }
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked.clear();
        self.type_bytes(text.as_bytes().to_vec(), false, cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
