//! Keys protect a draft immediately. After quiet, the cursor row can
//! resolve an uncertain edit without knowing which program handled it.

use crate::screen::Screen;

/// Alternate screen, cursor column and row text fingerprint.
type Prompt = (bool, usize, u64);

#[derive(Clone, Copy)]
pub(super) struct Draft {
    pub(super) line: Line,
    empty: Option<Prompt>,
    primary: Option<Prompt>,
    check: bool,
}

impl Draft {
    pub(super) fn restored(draft: bool) -> Self {
        Self { line: Line::restored(draft), empty: None, primary: None, check: false }
    }

    pub(super) fn keys(&mut self, data: &[u8], paste: bool, screen: &Screen) {
        let (next, edits_only) = self.line.parse(data, paste);
        if !self.line.draft() && next.draft() {
            self.empty = Some(screen.cursor_row());
            // A wheel event can send arrows while a full-screen program
            // is open and the program can exit before the quiet tick.
            self.primary = screen.alt().then(|| screen.primary_cursor_row());
            self.check = true;
        }
        // A hidden or delayed echo is no proof of erasure. After typing,
        // require a visible departure from the empty prompt before an edit.
        self.check = edits_only
            && next == Line::Unknown
            && (self.check || self.empty.is_some_and(|(alt, _, text)| {
                let (current_alt, _, current_text) = screen.cursor_row();
                alt == current_alt && text != current_text
            }));
        if !self.check || !screen.alt() {
            self.primary = None;
        }
        self.line = next;
    }

    pub(super) fn program(self, data: &[u8]) -> Self {
        if self.line.program(data).draft() {
            self
        } else {
            Self::restored(false)
        }
    }

    /// Sample once per edit. Later unrelated output cannot erase a draft.
    pub(super) fn settle(&mut self, screen: &Screen) -> bool {
        if !self.check || screen.sync_due().is_some() {
            return false;
        }
        self.check = false;
        let row = Some(screen.cursor_row());
        if self.empty == row || self.primary == row {
            *self = Self::restored(false);
            return true;
        }
        false
    }
}

/// What skiffd knows of the line a person types into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Line {
    /// This many characters typed and not sent. 0: no draft.
    Chars(usize),
    /// As `Chars`, and the last key typed was `\`: an Enter after it can
    /// add a line instead of sending (Claude Code, a shell).
    Backslash(usize),
    /// A key whose effect on the line skiffd cannot know went in: a cursor
    /// key, Tab, Ctrl+U, a paste. The character count is lost.
    Unknown,
    /// Only marker progress crosses writes. An empty paste may restore
    /// a known empty line only if no payload byte interrupted the markers.
    Opening { matched: usize, empty: bool },
    Pasting { matched: usize, empty: bool },
}

/// One key from a person, as it changes the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Key {
    /// Printable characters: this many.
    Text { chars: usize, backslash: bool },
    Enter,
    /// Backspace.
    Erase,
    /// Unmodified forward Delete.
    Delete,
    /// Ctrl+C.
    Cancel,
    /// A lone Esc.
    Esc,
    /// Cursor movement without history recall.
    Move,
    /// A mode change or redraw cannot add text to an empty line.
    Control,
    /// A terminal report without a key press.
    Report,
    /// Number of bytes of the opening marker in this write.
    PasteStart(usize),
    /// Anything else: its effect on the line is not known.
    Other,
}

impl Line {
    pub(super) const EMPTY: Line = Line::Chars(0);

    /// The person has a draft, or may have one.
    pub(super) fn draft(self) -> bool {
        self != Line::EMPTY
    }

    pub(super) fn in_paste(self) -> bool {
        matches!(self, Line::Pasting { .. } | Line::Opening { .. })
    }

    /// The line after a reload, which keeps only [`Line::draft`].
    pub(super) fn restored(draft: bool) -> Line {
        if draft {
            Line::Unknown
        } else {
            Line::EMPTY
        }
    }

    /// The line after the person's keys `data`.
    #[cfg(test)]
    fn keys(self, data: &[u8], paste: bool) -> Line {
        self.parse(data, paste).0
    }

    /// Only an edit without text, paste or submit can be settled by a redraw.
    fn parse(self, data: &[u8], paste: bool) -> (Line, bool) {
        let mut edits_only = !paste && !self.in_paste();
        // A marked paste is one operation. Its controls are not evidence
        // of a submit, cancellation or edit, even without PTY brackets.
        if paste && data.iter().any(|&b| b < 0x20 || b == 0x7f) {
            let line = match self {
                Line::Pasting { .. } => Line::Pasting { matched: 0, empty: false },
                _ => Line::Unknown,
            };
            return (line, false);
        }
        let mut line = self;
        let mut rest = data;
        while !rest.is_empty() {
            match line {
                Line::Opening { matched, empty } => {
                    let suffix = &PASTE_START[matched..];
                    if suffix.starts_with(rest) && rest.len() < suffix.len() {
                        return (Line::Opening { matched: matched + rest.len(), empty }, false);
                    }
                    if let Some(body) = rest.strip_prefix(suffix) {
                        line = Line::Pasting { matched: 0, empty };
                        rest = body;
                        continue;
                    }
                    // A different CSI sequence may recall history.
                    line = Line::Unknown;
                }
                Line::Pasting { matched, empty } => {
                    let (len, next) = paste_body(rest, matched, empty);
                    line = next;
                    rest = &rest[len..];
                    continue;
                }
                _ => {}
            }
            let (len, key) = next_key(rest);
            if matches!(key, Key::Text { .. } | Key::PasteStart(_) | Key::Enter | Key::Cancel) {
                edits_only = false;
            }
            line = line.apply(key);
            rest = &rest[len..];
        }
        (line, edits_only)
    }

    /// The line after a program's input `data` (`skiff send`, a resume
    /// command). Its text is not the person's; its Enter sends the line,
    /// with whatever the person had in it.
    pub(super) fn program(self, data: &[u8]) -> Line {
        let mut line = self;
        let mut rest = data;
        while !rest.is_empty() {
            let (len, key) = next_key(rest);
            rest = &rest[len..];
            if key == Key::Enter {
                line = Line::EMPTY;
            } else if key == Key::PasteStart(PASTE_START.len()) {
                let (body, _) = paste_body(rest, 0, false);
                rest = &rest[body..];
            }
        }
        line
    }

    fn apply(self, key: Key) -> Line {
        use Line::{Backslash, Chars, Unknown};
        match (self, key) {
            (_, Key::Report) => self,
            (_, Key::PasteStart(matched)) if matched == PASTE_START.len() => {
                Line::Pasting { matched: 0, empty: !self.draft() }
            }
            (_, Key::PasteStart(matched)) => Line::Opening { matched, empty: !self.draft() },
            (Backslash(_), Key::Enter) => Unknown,
            (_, Key::Enter | Key::Cancel) => Line::EMPTY,
            (Chars(n) | Backslash(n), Key::Text { chars, backslash }) => {
                if backslash {
                    Backslash(n + chars)
                } else {
                    Chars(n + chars)
                }
            }
            (Chars(n) | Backslash(n), Key::Erase) => Chars(n.saturating_sub(1)),
            // Movement cannot recall history. On a nonempty line it makes
            // the cursor position unknown, so keep the draft until submit.
            (Chars(0), Key::Esc | Key::Move | Key::Control) => Line::EMPTY,
            // Delete has nothing to remove on an empty line. On a draft
            // we cannot count it as a Backspace or assume what it removed.
            (Chars(0), Key::Delete) => Line::EMPTY,
            _ => Unknown,
        }
    }
}

/// Use the same report boundaries for input accounting and mixed writes.
pub(super) fn reports_only(mut data: &[u8]) -> bool {
    while !data.is_empty() {
        if !data.starts_with(b"\x1b[") {
            return false;
        }
        let (len, key) = next_key(data);
        if key != Key::Report {
            return false;
        }
        data = &data[len..];
    }
    true
}

/// The first key in `data`, and its length in bytes.
fn next_key(data: &[u8]) -> (usize, Key) {
    match data[0] {
        b'\r' | b'\n' => (1, Key::Enter),
        0x7f | 0x08 => (1, Key::Erase),
        0x01 | 0x05 => (1, Key::Move), // Ctrl+A, Ctrl+E
        0x0c => (1, Key::Control), // Ctrl+L
        0x03 => (1, Key::Cancel),
        0x1b => escape(data),
        0x00..=0x1f => (1, Key::Other),
        _ => {
            // Printable text up to the next control byte, as characters:
            // UTF-8 continuation bytes are not characters of their own.
            let len = data.iter().position(|&b| b < 0x20 || b == 0x7f).unwrap_or(data.len());
            let text = &data[..len];
            let chars = text.iter().filter(|&&b| b & 0xc0 != 0x80).count();
            (len, Key::Text { chars, backslash: text.last() == Some(&b'\\') })
        }
    }
}

const PASTE_START: &[u8] = b"\x1b[200~";
const PASTE_END: &[u8] = b"\x1b[201~";

/// Only the closing marker can end a paste. Its first byte occurs
/// nowhere else in the marker, so a mismatch can restart only at Esc.
fn paste_body(data: &[u8], mut matched: usize, mut empty: bool) -> (usize, Line) {
    for (i, &byte) in data.iter().enumerate() {
        if byte == PASTE_END[matched] {
            matched += 1;
            if matched == PASTE_END.len() {
                return (i + 1, if empty { Line::EMPTY } else { Line::Unknown });
            }
        } else {
            empty = false;
            matched = usize::from(byte == PASTE_END[0]);
        }
    }
    (data.len(), Line::Pasting { matched, empty })
}

/// A key that starts with Esc: a lone Esc, Alt with a key, a CSI or SS3
/// sequence, a bracketed paste, or a focus or mouse report.
fn escape(data: &[u8]) -> (usize, Key) {
    if let Some(body) = data.strip_prefix(PASTE_START) {
        if body.starts_with(PASTE_END) {
            return (PASTE_START.len() + PASTE_END.len(), Key::Report);
        }
        return (PASTE_START.len(), Key::PasteStart(PASTE_START.len()));
    }
    if data.len() >= 2 && PASTE_START.starts_with(data) {
        return (data.len(), Key::PasteStart(data.len()));
    }
    match data {
        [0x1b, b'[' | b'O', b'C' | b'D' | b'H' | b'F', ..] => return (3, Key::Move),
        [0x1b, b'[', b'1' | b'4' | b'7' | b'8', b'~', ..] => return (4, Key::Move),
        [0x1b, b'[', b'2', b'~', ..] => return (4, Key::Control),
        [0x1b, b'[', b'3', b'~', ..] => return (4, Key::Delete),
        _ => {}
    }
    match data.get(1) {
        None => (1, Key::Esc),
        Some(b'[') => csi(data),
        Some(b'O') => (data.len().min(3), Key::Other),
        // Alt with a key, or Esc and a key typed together.
        Some(_) => (2, Key::Other),
    }
}

/// A CSI sequence: focus and mouse reports, and the kitty keyboard
/// protocol's `CSI code [; mods] u` for the keys that change the line.
fn csi(data: &[u8]) -> (usize, Key) {
    if data.starts_with(b"\x1b[I") || data.starts_with(b"\x1b[O") {
        return (3, Key::Report);
    }
    if data.starts_with(b"\x1b[M") {
        return match data.get(3..6) {
            Some(bytes) if bytes.iter().all(|&b| b >= 0x20) => (6, Key::Report),
            _ => (3, Key::Other),
        };
    }
    let mut end = 2;
    while end < data.len() && (0x20..=0x3f).contains(&data[end]) {
        end += 1;
    }
    let Some(&last) = data.get(end) else { return (data.len(), Key::Other) };
    let len = end + 1;
    let params = &data[2..end];
    if params.first() == Some(&b'<') && matches!(last, b'M' | b'm') {
        let mut fields = params[1..].split(|&b| b == b';');
        let valid = (0..3).all(|_| fields.next().is_some_and(|f| !f.is_empty() && f.iter().all(u8::is_ascii_digit)));
        if valid && fields.next().is_none() {
            return (len, Key::Report);
        }
    }
    if last != b'u' {
        return (len, Key::Other);
    }
    let text = std::str::from_utf8(params).unwrap_or("");
    let mut fields = text.split(';');
    let code = fields.next().and_then(|c| c.split(':').next()).and_then(|c| c.parse::<u32>().ok());
    let mut modifiers = fields.next().unwrap_or("1").split(':');
    let mods = modifiers.next().and_then(|m| m.parse::<u32>().ok());
    let event = modifiers.next().unwrap_or("1");
    // Only a press or repeat can edit the line. In particular, releasing
    // Enter or Backspace must not submit or erase the next draft.
    if modifiers.next().is_some() || fields.next().is_some() || !matches!(mods, Some(1..=256)) {
        return (len, Key::Other);
    }
    let Some(code) = code.and_then(char::from_u32) else { return (len, Key::Other) };
    if event == "3" {
        return (len, Key::Report);
    }
    if !matches!(event, "1" | "2") {
        return (len, Key::Other);
    }
    let key = match (u32::from(code), mods) {
        (57441..=57454, _) => Key::Report, // Kitty modifier keys
        (13, Some(1)) => Key::Enter,
        (127 | 8, Some(1)) => Key::Erase,
        (27, Some(1)) => Key::Esc,
        (99, Some(5)) => Key::Cancel,
        (0xe000..=0xf8ff, _) => Key::Other, // Private codes include history keys.
        (_, Some(1)) if !code.is_control() => Key::Text { chars: 1, backslash: code == '\\' },
        _ => Key::Other,
    };
    (len, key)
}

#[cfg(test)]
mod tests {
    use super::Line;

    fn after(keys: &[&[u8]]) -> Line {
        keys.iter().fold(Line::EMPTY, |line, k| line.keys(k, false))
    }

    /// #305: a person's text sets the draft; one space is a draft.
    #[test]
    fn draft_set_by_person_text() {
        assert!(after(&[b"f", b"i", b"x"]).draft());
        assert!(after(&[b" "]).draft());
        assert_eq!(after(&["héllo".as_bytes()]), Line::Chars(5));
        assert!(after(&[b"\x1b[I", b"\x1b[<64;10;5M", b"\x1b[O"]) == Line::EMPTY, "a report is no key");
    }

    /// #305: an Enter sends the line; Ctrl+C drops it.
    #[test]
    fn draft_cleared_by_submit() {
        assert_eq!(after(&[b"fix the tests", b"\r"]), Line::EMPTY);
        assert_eq!(after(&[b"half a", b"\x03"]), Line::EMPTY);
        assert_eq!(after(&[b"x", b"\x1b[13u"]), Line::EMPTY, "kitty Enter");
        assert_eq!(after(&[b"x", b"\x1b[99;5u"]), Line::EMPTY, "kitty Ctrl+C");
        assert_eq!(after(&[b"\x1b[A", b"\r"]), Line::EMPTY, "Enter ends an unknown line too");
        // `\` then Enter adds a line in Claude Code and a shell.
        assert_eq!(after(&[b"one \\", b"\r"]), Line::Unknown);
    }

    /// #305: Backspaces that take out every character typed leave no draft.
    #[test]
    fn backspace_count_reaches_empty() {
        assert_eq!(after(&[b"ab", b"\x7f"]), Line::Chars(1));
        assert_eq!(after(&[b"ab", b"\x7f", b"\x7f"]), Line::EMPTY);
        assert_eq!(after(&[b"a", b"\x7f", b"\x7f", b"\x08"]), Line::EMPTY);
        assert_eq!(after(&[b"a", b"\x1b[127u"]), Line::EMPTY, "kitty Backspace");
    }

    /// #305: a key whose effect skiffd cannot know holds delivery
    /// pending a screen check. Backspace alone cannot settle it.
    #[test]
    fn unknown_key_counts_as_draft() {
        for key in [&b"\x1b[A"[..], b"\t", b"\x15", b"\x17", b"\x1bOA", b"\x1bb", b"\x1b[200~pasted\x1b[201~", b"\x1b[97;5u"] {
            let line = after(&[key]);
            assert_eq!(line, Line::Unknown, "{key:?}");
            assert!(line.keys(b"\x7f", false).draft(), "{key:?}");
        }
        assert_eq!(after(&[b"\x1b"]), Line::EMPTY, "Esc on an empty line");
        assert_eq!(after(&[b"text", b"\x1b"]), Line::Unknown, "Esc on a draft");
    }

    #[test]
    fn plain_delete_only_preserves_known_empty() {
        let delete = b"\x1b[3~";
        assert_eq!(after(&[delete]), Line::EMPTY);
        assert_eq!(Line::EMPTY.keys(delete, true), Line::Unknown);
        assert_eq!(after(&[b"x", delete, b"\x7f"]), Line::Unknown);
        assert_eq!(after(&[b"\x1b[3~x"]), Line::Chars(1));
        for keys in [&b"\x1b[A"[..], b"\x1b[B", b"\x1b[3;2~", b"\x1b[200~\x1b[3~\x1b[201~"] {
            assert_eq!(after(&[keys, delete]), Line::Unknown, "{keys:?}");
        }
    }

    /// #305: a program's input never sets the draft; its Enter sends it.
    #[test]
    fn program_input_never_sets_draft() {
        assert_eq!(Line::EMPTY.program(b"[watch] pane x ended its turn."), Line::EMPTY);
        assert_eq!(Line::EMPTY.program(b"\x1b[200~text\x1b[201~"), Line::EMPTY);
        assert_eq!(Line::Chars(4).program(b"\r"), Line::EMPTY);
        assert_eq!(Line::Unknown.program(b"more text"), Line::Unknown);
    }
}
