//! Icons as GPUI SVG assets. GPUI draws an SVG as a mask in the element's
//! text color, so each glyph keeps its shape and takes its color at the call.
//! The agent glyphs and state marks are those of `appearance/agentIcon.ts`
//! and `appearance/stateIcon.ts`; the rest are the Lucide outlines the
//! desktop app uses.
use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};
use skiff_core::session::{Role, SessionInfo};

const LUCIDE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">"##;
const MARK: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round">"##;
const GLYPH: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">"##;

const ICONS: &[(&str, &str, &str)] = &[
    // Agents: a plain shape per agent, not a vendor logo.
    (
        "claude",
        GLYPH,
        r##"<g stroke="#000" stroke-width="2" stroke-linecap="round"><path d="M8 1.5v13M1.5 8h13M3.4 3.4l9.2 9.2M12.6 3.4l-9.2 9.2"/></g>"##,
    ),
    (
        "codex",
        GLYPH,
        r##"<path d="M8 1.5l5.6 3.25v6.5L8 14.5l-5.6-3.25v-6.5z" fill="none" stroke="#000" stroke-width="1.8" stroke-linejoin="round"/><circle cx="8" cy="8" r="1.8" fill="#000"/>"##,
    ),
    (
        "gemini",
        GLYPH,
        r##"<path d="M8 1c.6 4.4 2.6 6.4 7 7-4.4.6-6.4 2.6-7 7-.6-4.4-2.6-6.4-7-7 4.4-.6 6.4-2.6 7-7z" fill="#000"/>"##,
    ),
    (
        "grok",
        GLYPH,
        r##"<circle cx="8" cy="8" r="5.8" fill="none" stroke="#000" stroke-width="1.8"/><path d="M3.2 12.8L12.8 3.2" stroke="#000" stroke-width="1.8" stroke-linecap="round"/>"##,
    ),
    (
        "opencode",
        GLYPH,
        r##"<path d="M5.5 2.5H2.5v11h3M10.5 2.5h3v11h-3" fill="none" stroke="#000" stroke-width="1.8" stroke-linecap="square"/>"##,
    ),
    (
        "hermes",
        GLYPH,
        r##"<path d="M8 1.5v13M3 3.5c1.5 1.5 3.5 1.5 5 0 1.5 1.5 3.5 1.5 5 0" fill="none" stroke="#000" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"##,
    ),
    (
        "pi",
        GLYPH,
        r##"<path d="M2 4h12M5.5 4v9.5M10.5 4v7.5c0 1.2.6 2 2 2" fill="none" stroke="#000" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"##,
    ),
    (
        "shell",
        GLYPH,
        r##"<path d="M2.5 4l4 4-4 4M8 12.5h5.5" fill="none" stroke="#000" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"##,
    ),
    (
        "other",
        GLYPH,
        r##"<rect x="2" y="3" width="12" height="10" fill="none" stroke="#000" stroke-width="1.6"/><path d="M4.5 6.5l2 1.5-2 1.5" fill="none" stroke="#000" stroke-width="1.4"/>"##,
    ),
    // State marks.
    (
        "working",
        MARK,
        r##"<path d="M2 15h20l-4 5H6z"/><path d="M12 15V3l7 10h-7"/>"##,
    ),
    (
        "bell",
        MARK,
        r##"<path d="M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9"/><path d="M10.3 21a1.94 1.94 0 0 0 3.4 0"/>"##,
    ),
    (
        "flag",
        MARK,
        r##"<path d="M5 21V4"/><path d="M5 4h13l-3 4.5 3 4.5H5"/>"##,
    ),
    (
        "ok",
        MARK,
        r##"<circle cx="12" cy="12" r="10"/><path d="M8 12l3 3 5-6"/>"##,
    ),
    (
        "failed",
        MARK,
        r##"<circle cx="12" cy="12" r="10"/><path d="M9 9l6 6M15 9l-6 6"/>"##,
    ),
    // Lucide outlines.
    ("chevron", LUCIDE, r##"<path d="m6 9 6 6 6-6"/>"##),
    (
        "plus",
        LUCIDE,
        r##"<path d="M5 12h14"/><path d="M12 5v14"/>"##,
    ),
    (
        "branch",
        LUCIDE,
        r##"<line x1="6" x2="6" y1="3" y2="15"/><circle cx="18" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="M18 9a9 9 0 0 1-9 9"/>"##,
    ),
    (
        "group",
        LUCIDE,
        r##"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M12 3v18"/>"##,
    ),
    (
        "tree",
        LUCIDE,
        r##"<path d="M21 12h-8"/><path d="M21 6H8"/><path d="M21 18h-8"/><path d="M3 6v4c0 1.1.9 2 2 2h3"/><path d="M3 10v6c0 1.1.9 2 2 2h3"/>"##,
    ),
    (
        "monitor",
        LUCIDE,
        r##"<rect width="20" height="14" x="2" y="3" rx="2"/><line x1="8" x2="16" y1="21" y2="21"/><line x1="12" x2="12" y1="17" y2="21"/>"##,
    ),
    (
        "folder",
        LUCIDE,
        r##"<path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/>"##,
    ),
    // The pane head's view controls and the status bar's memory mark, as `ui/runes.ts` draws them.
    (
        "view-maximize",
        LUCIDE,
        r##"<path d="M8 3H5C3.9 3 3 3.9 3 5V8M16 3H19C20.1 3 21 3.9 21 5V8M21 16V19C21 20.1 20.1 21 19 21H16M8 21H5C3.9 21 3 20.1 3 19V16"/>"##,
    ),
    (
        "view-restore",
        LUCIDE,
        r##"<path d="M3 8H6C7.1 8 8 7.1 8 6V3M16 3V6C16 7.1 16.9 8 18 8H21M21 16H18C16.9 16 16 16.9 16 18V21M8 21V18C8 16.9 7.1 16 6 16H3"/>"##,
    ),
    (
        "view-focus",
        LUCIDE,
        r##"<path d="M8 3H5C3.9 3 3 3.9 3 5V8M16 3H19C20.1 3 21 3.9 21 5V8M21 16V19C21 20.1 20.1 21 19 21H16M8 21H5C3.9 21 3 20.1 3 19V16M12 15C13.6569 15 15 13.6569 15 12C15 10.3431 13.6569 9 12 9C10.3431 9 9 10.3431 9 12C9 13.6569 10.3431 15 12 15Z"/>"##,
    ),
    // `hostIcon` of hostsPanel.ts: this computer.
    (
        "host",
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="1.6">"##,
        r##"<rect x="3" y="4" width="18" height="12"/><path d="M8 20h8M12 16v4"/>"##,
    ),
    // The view tabs of `ui/tabIcons.ts`.
    (
        "tab-tree",
        LUCIDE,
        r##"<path d="M21 12h-8M21 6H8M21 18h-8M3 6v4c0 1.1.9 2 2 2h3M3 10v6c0 1.1.9 2 2 2h3"/>"##,
    ),
    (
        "tab-skippers",
        LUCIDE,
        r##"<path d="M5 10v5a5 5 0 0 0 5 5h4a5 5 0 0 0 5-5v-5M3 10h18M6 10a6 6 0 0 1 12 0M9.5 14v1.5M14.5 14v1.5"/>"##,
    ),
    ("x", LUCIDE, r##"<path d="M6 6l12 12M18 6L6 18"/>"##),
    (
        "memory",
        LUCIDE,
        r##"<path d="M4 6H20C21.1 6 22 6.9 22 8V16H2V8C2 6.9 2.9 6 4 6ZM6 16V19M10 16V19M14 16V19M18 16V19M6 10V12M10 10V12M14 10V12M18 10V12"/>"##,
    ),
];

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let name = path
            .strip_prefix("icons/")
            .and_then(|p| p.strip_suffix(".svg"));
        Ok(ICONS
            .iter()
            .find(|(n, ..)| Some(*n) == name)
            .map(|(_, head, body)| Cow::Owned(format!("{head}{body}</svg>").into_bytes())))
    }
    fn list(&self, _: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .map(|(n, ..)| format!("icons/{n}.svg").into())
            .collect())
    }
}

pub fn path(name: &str) -> SharedString {
    format!("icons/{name}.svg").into()
}

/// The agent kind of a program name, as `agentKind` reads it.
fn by_program(word: &str) -> Option<&'static str> {
    Some(match word {
        "claude" => "claude",
        "codex" => "codex",
        "gemini" | "agy" => "gemini",
        "grok" => "grok",
        "opencode" => "opencode",
        "hermes" => "hermes",
        "pi" => "pi",
        _ => return None,
    })
}

const SHELLS: &[&str] = &[
    "bash", "zsh", "fish", "sh", "dash", "nu", "elvish", "xonsh", "ksh", "tcsh",
];

fn base(p: &str) -> String {
    p.rsplit('/').next().unwrap_or(p).to_lowercase()
}

/// The foreground program when the daemon reads it; else the title, label and command.
pub fn agent_kind(s: &SessionInfo) -> &'static str {
    if let Some(prog) = &s.foreground_program {
        let prog = base(prog);
        return by_program(&prog).unwrap_or(if SHELLS.contains(&prog.as_str()) {
            "shell"
        } else {
            "other"
        });
    }
    let known = |v: &str| {
        v.to_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .find_map(by_program)
    };
    if let Some(k) = s
        .title
        .as_deref()
        .and_then(known)
        .or_else(|| known(&s.label))
    {
        return k;
    }
    let prog = base(&s.command);
    by_program(&prog).unwrap_or(
        if s.role == Role::Shell || SHELLS.contains(&prog.as_str()) {
            "shell"
        } else {
            "other"
        },
    )
}

/// The agent kind of a launch menu entry, from its id and command line.
pub fn agent_id_kind(id: &str, command: &str) -> &'static str {
    by_program(id)
        .or_else(|| {
            command
                .split_whitespace()
                .next()
                .map(base)
                .as_deref()
                .and_then(by_program)
        })
        .unwrap_or("other")
}

/// Each glyph's own color, as in agentIcon.ts.
pub fn agent_color(kind: &str) -> u32 {
    match kind {
        "claude" => 0xd97757,
        "codex" => 0x10a37f,
        "gemini" => 0x8ab4f8,
        "grok" => 0xe6e8eb,
        "opencode" => 0xe0c07e,
        "hermes" => 0xc3a6ff,
        "pi" => 0x7cc7b8,
        _ => 0x9aa3ae,
    }
}
