//! The keymap: each action's key, from the defaults and the `[keys]` table of
//! `client.toml`, as `app/keys.ts` of the desktop app builds it. A key the
//! person set runs its action, and the action's default key no longer does.
//! The menus and the F1 sheet show the keys from here.
use std::{collections::BTreeMap, sync::OnceLock};

use gpui::{KeyDownEvent, Modifiers};

use crate::settings::Tab;

/// The actions this client has, each with its default key as `[keys]` spells
/// it, and its key after Ctrl+Shift as the menus name it.
const ACTIONS: [(&str, &str, Option<&str>); 56] = [
    ("palette", "ctrl+shift+p", Some("p")),
    ("new-session", "ctrl+shift+t", Some("t")),
    ("new-worktree", "ctrl+shift+n", Some("n")),
    ("add-project", "ctrl+shift+o", Some("o")),
    ("end-session", "ctrl+shift+k", Some("k")),
    ("split-right", "ctrl+shift+d", Some("d")),
    ("split-down", "ctrl+shift+s", Some("s")),
    ("close-pane", "ctrl+shift+w", Some("w")),
    ("next-waiting", "ctrl+shift+j", Some("j")),
    ("back", "ctrl+shift+b", Some("b")),
    ("rename", "ctrl+shift+r", Some("r")),
    (
        "copy",
        if cfg!(target_os = "macos") {
            "ctrl+c"
        } else {
            "ctrl+shift+c"
        },
        Some("c"),
    ),
    (
        "paste",
        if cfg!(target_os = "macos") {
            "ctrl+v"
        } else {
            "ctrl+shift+v"
        },
        Some("v"),
    ),
    ("font-bigger", "ctrl+shift+=", Some("=")),
    ("font-smaller", "ctrl+shift+-", Some("-")),
    ("font-reset", "ctrl+shift+0", Some("0")),
    ("app-font-bigger", "ctrl+shift+alt+=", None),
    ("app-font-smaller", "ctrl+shift+alt+-", None),
    ("app-font-reset", "ctrl+shift+alt+0", None),
    ("settings", "ctrl+shift+,", Some(",")),
    (
        "quit",
        if cfg!(target_os = "macos") {
            "ctrl+q"
        } else {
            "ctrl+shift+q"
        },
        Some("q"),
    ),
    ("focus-left", "ctrl+shift+alt+left", None),
    ("focus-right", "ctrl+shift+alt+right", None),
    ("focus-up", "ctrl+shift+alt+up", None),
    ("focus-down", "ctrl+shift+alt+down", None),
    ("project-menu", "ctrl+shift+m", Some("m")),
    ("project-folder", "ctrl+shift+z", Some("z")),
    ("project-copy-path", "ctrl+shift+y", Some("y")),
    ("project-color", "ctrl+shift+i", Some("i")),
    ("project-changes", "ctrl+shift+g", Some("g")),
    ("project-files", "ctrl+shift+h", Some("h")),
    ("ledger-tasks", "ctrl+shift+alt+g", None),
    ("ledger-schedules", "ctrl+shift+alt+h", None),
    ("region-next", "f6", None),
    ("region-prev", "shift+f6", None),
    ("session-next", "ctrl+shift+down", Some("down")),
    ("session-prev", "ctrl+shift+up", Some("up")),
    ("list-project", "ctrl+shift+left", Some("left")),
    ("list-back", "ctrl+shift+right", Some("right")),
    ("list-main", "ctrl+shift+home", Some("home")),
    ("shortcuts", "f1", Some("f1")),
    ("focus-mode", "ctrl+shift+e", Some("e")),
    ("maximize", "ctrl+shift+enter", Some("enter")),
    ("skiff-agent", "ctrl+shift+l", Some("l")),
    ("sidebar-view", "ctrl+shift+alt+s", None),
    ("usage", "ctrl+shift+.", None),
    ("theme", "ctrl+shift+x", Some("x")),
    ("find", "ctrl+shift+f", Some("f")),
    ("ledger", "ctrl+shift+alt+l", None),
    ("child-next", "ctrl+shift+pagedown", None),
    ("child-prev", "ctrl+shift+pageup", None),
    ("mission-control", "ctrl+shift+a", Some("a")),
    ("images", "ctrl+shift+alt+f", None),
    ("images-gallery", "", None),
    ("send-task", "ctrl+shift+alt+d", None),
    ("new-session-in-project", "ctrl+shift+alt+t", None),
];

/// A key with its modifiers. Ctrl means the platform's primary modifier.
#[derive(Clone, PartialEq, Debug)]
pub struct Combo {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: String,
}

/// `parse` of keys.ts: "ctrl+shift+p", with its aliases. `None`: no key.
pub fn parse(spec: &str) -> Option<Combo> {
    let lower = spec.to_lowercase();
    let mut parts: Vec<&str> = lower.split('+').map(str::trim).collect();
    // "ctrl++" splits into an empty last part: the key is "+".
    if parts.len() > 1 && parts.last() == Some(&"") {
        parts.truncate(parts.len() - 2);
        parts.push("+");
    }
    let key = parts.pop().filter(|k| !k.is_empty())?;
    let key = match key {
        "arrowleft" => "left",
        "arrowright" => "right",
        "arrowup" => "up",
        "arrowdown" => "down",
        "plus" | "+" => "=",
        "minus" => "-",
        "comma" => ",",
        "period" => ".",
        "esc" => "escape",
        " " => "space",
        k => k,
    };
    Some(Combo {
        ctrl: parts.contains(&"ctrl"),
        shift: parts.contains(&"shift"),
        alt: parts.contains(&"alt"),
        key: key.to_owned(),
    })
}

/// `label` of keys.ts: "Ctrl+Alt+Shift+K".
fn label(c: &Combo) -> String {
    let key = match c.key.as_str() {
        "pageup" => "PageUp".to_owned(),
        "pagedown" => "PageDown".to_owned(),
        k if k.chars().count() == 1 => k.to_uppercase(),
        k if k.starts_with('f') && k[1..].chars().all(|d| d.is_ascii_digit()) => k.to_uppercase(),
        k => {
            let mut word = k.to_owned();
            if let Some(first) = word.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            word
        }
    };
    let ctrl = if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl"
    };
    let mut parts = Vec::new();
    if c.ctrl {
        parts.push(ctrl);
    }
    if c.alt {
        parts.push("Alt");
    }
    if c.shift {
        parts.push("Shift");
    }
    parts.push(&key);
    parts.join("+")
}

pub struct Keymap {
    /// Each action's key now. An action with no key is not here.
    now: Vec<(&'static str, Combo)>,
    /// The actions whose key the person set.
    set: Vec<&'static str>,
}

static KEYMAP: OnceLock<Keymap> = OnceLock::new();

/// `setKeymap`: the defaults, then the `[keys]` overrides. A name that is no
/// action is left out. An empty key takes the action's key away.
pub fn build(overrides: &BTreeMap<String, String>) -> Keymap {
    let mut now = Vec::new();
    let mut set = Vec::new();
    for (action, default, _) in ACTIONS {
        // Actions that are off have no key: the keydown stays free.
        if !crate::task_dialog::ENABLED && crate::task_dialog::ACTIONS.contains(&action) {
            continue;
        }
        let spec = match overrides.get(action) {
            Some(spec) => {
                set.push(action);
                spec.as_str()
            }
            None => default,
        };
        if let Some(combo) = parse(spec) {
            now.push((action, combo));
        }
    }
    Keymap { now, set }
}

/// Call once at start, with the `[keys]` table of `client.toml`.
pub fn init(overrides: &BTreeMap<String, String>) {
    let _ = KEYMAP.set(build(overrides));
}

fn keymap() -> &'static Keymap {
    KEYMAP.get_or_init(|| build(&BTreeMap::new()))
}

fn default_of(action: &str) -> Option<Combo> {
    ACTIONS
        .iter()
        .find(|(a, ..)| *a == action)
        .and_then(|(_, spec, _)| parse(spec))
}

/// The action's key as the menus and the F1 sheet show it, or "" for none.
pub fn label_of(action: &str) -> String {
    keymap()
        .now
        .iter()
        .find(|(a, _)| *a == action)
        .map(|(_, c)| label(c))
        .unwrap_or_default()
}

/// Menu items use either the action name or its default Ctrl+Shift key.
fn menu_action(token: &str) -> Option<&'static str> {
    let (action, ..) = ACTIONS
        .iter()
        .find(|(name, _, t)| *name == token || *t == Some(token))?;
    Some(*action)
}

pub fn menu_label(token: &str) -> Option<String> {
    menu_action(token).map(label_of)
}

/// GPUI parses "ctrl" as physical Control, unlike client.toml.
pub fn accelerator(token: &str) -> Option<String> {
    let action = menu_action(token)?;
    let (_, combo) = keymap().now.iter().find(|(a, _)| *a == action)?;
    let mut parts = Vec::new();
    if combo.ctrl {
        parts.push(if cfg!(target_os = "macos") {
            "cmd"
        } else {
            "ctrl"
        });
    }
    if combo.alt {
        parts.push("alt");
    }
    if combo.shift {
        parts.push("shift");
    }
    parts.push(&combo.key);
    Some(parts.join("-"))
}

/// After override translation, only Copy, Paste and Quit omit Shift on Mac.
pub fn shortcut(key: &str, m: Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        m.platform
            && !m.control
            && match key {
                "c" | "v" | "q" => !m.shift && !m.alt,
                "<" => true, // GPUI consumes Shift on punctuation.
                _ => m.shift,
            }
    } else {
        m.control && m.shift
    }
}

/// Click, wheel and folder picker shortcuts also accept Super outside macOS.
pub fn primary_gesture(m: Modifiers) -> bool {
    m.platform || (!cfg!(target_os = "macos") && m.control)
}

/// Menus compare the actual key to the displayed shortcut before remapping.
pub fn event_label(e: &KeyDownEvent) -> String {
    if cfg!(target_os = "macos") && e.keystroke.modifiers.control {
        return format!("Ctrl+{}", label(&combo_of(e)));
    }
    label(&combo_of(e))
}

/// The key a keydown means, with the modifiers held. Shift can change a
/// key's character and leave the Shift flag off.
fn combo_of(e: &KeyDownEvent) -> Combo {
    let m = e.keystroke.modifiers;
    let key = e.keystroke.key.to_ascii_lowercase();
    let (key, shifted) = match key.as_str() {
        "<" => (",", true),
        ">" => (".", true),
        "+" => ("=", true),
        "_" => ("-", true),
        ")" => ("0", true),
        k => (k, false),
    };
    Combo {
        ctrl: if cfg!(target_os = "macos") {
            m.platform
        } else {
            m.control
        },
        shift: m.shift || shifted,
        alt: m.alt,
        key: key.to_owned(),
    }
}

/// The keymap has already translated overrides to their default strokes.
/// GPUI may report Shift+= as "+" with no Shift flag.
pub fn font_key(e: &KeyDownEvent) -> Option<(i32, bool)> {
    let combo = combo_of(e);
    if cfg!(target_os = "macos") && e.keystroke.modifiers.control {
        return None;
    }
    if !combo.ctrl || !combo.shift {
        return None;
    }
    let step = match combo.key.as_str() {
        "=" => 1,
        "-" => -1,
        "0" => 0,
        _ => return None,
    };
    Some((step, combo.alt))
}

fn event_of(c: &Combo, from: &KeyDownEvent) -> KeyDownEvent {
    let mut e = from.clone();
    e.keystroke.key = c.key.clone();
    e.keystroke.key_char = None;
    e.keystroke.modifiers = Modifiers {
        control: c.ctrl && !cfg!(target_os = "macos"),
        platform: c.ctrl && cfg!(target_os = "macos"),
        shift: c.shift,
        alt: c.alt,
        function: false,
    };
    e
}

/// Fields can bind a chord before the window receives its keydown.
pub fn action_for(e: &KeyDownEvent) -> Option<&'static str> {
    if cfg!(target_os = "macos") && e.keystroke.modifiers.control {
        return None;
    }
    action_for_combo(&combo_of(e))
}

fn action_for_combo(combo: &Combo) -> Option<&'static str> {
    keymap()
        .now
        .iter()
        .find(|(_, c)| c == combo)
        .map(|(a, _)| *a)
}

pub fn field_action(field: &str, action: &str) -> bool {
    let navigation = matches!(action,
        "session-next" | "session-prev" | "list-project" | "list-back" | "settings" | "usage" | "quit"
    );
    match field {
        crate::inputs::PALETTE => action == "palette",
        crate::find::FIELD => action == "find",
        crate::menubar::KEYS_SEARCH => action == "shortcuts",
        crate::mission::FIELD => navigation || matches!(action,
            "palette" | "mission-control" | "maximize" | "focus-mode" | "next-waiting"
            | "project-menu" | "skiff-agent" | "ledger"
        ),
        _ => field.starts_with("set.") && navigation,
    }
}

/// What a keydown is, under the keymap.
pub enum Pressed {
    /// The keydown as it came: no key was set that changes it.
    Same,
    /// The key of an action whose key the person set: this is the action's
    /// default keydown, which the handlers know.
    Action(KeyDownEvent),
    /// The default key of an action that has another key now, or none: it is
    /// no app key. The terminal can have it.
    Free,
    /// Dispatch these by page. Settings › Files has no default key.
    Page(Tab),
}

pub fn pressed(e: &KeyDownEvent) -> Pressed {
    // A physical Control chord must not match a bare override on macOS.
    if cfg!(target_os = "macos") && e.keystroke.modifiers.control {
        return Pressed::Same;
    }
    let map = keymap();
    if map.set.is_empty()
        && !matches!(e.keystroke.key.as_str(), "." | ">")
        && !e.keystroke.modifiers.platform
    {
        return Pressed::Same;
    }
    let combo = combo_of(e);
    if let Some(action) = action_for_combo(&combo) {
        match action {
            "usage" => return Pressed::Page(Tab::Usage),
            "images-gallery" => return Pressed::Page(Tab::Files),
            _ => {}
        }
        if !map.set.contains(&action) {
            return Pressed::Same;
        }
        return match default_of(action) {
            Some(default) => Pressed::Action(event_of(&default, e)),
            None => Pressed::Same,
        };
    }
    // No action has this key now. It was the default of one that moved.
    let moved = map
        .set
        .iter()
        .any(|action| default_of(action).is_some_and(|d| d == combo));
    if moved { Pressed::Free } else { Pressed::Same }
}

#[cfg(test)]
mod off_tests {
    use super::build;

    /// While the task dialogs are off, their actions have no key, also one
    /// set in `[keys]`: Ctrl+Shift+Alt+D and Ctrl+Shift+Alt+T stay free.
    #[test]
    fn task_dialog_keys_are_free_while_off() {
        let mut set = std::collections::BTreeMap::new();
        set.insert("send-task".to_owned(), "ctrl+shift+alt+d".to_owned());
        let map = build(&set);
        let bound = map.now.iter().any(|(a, _)| crate::task_dialog::ACTIONS.contains(a));
        assert_eq!(bound, crate::task_dialog::ENABLED);
    }
}
