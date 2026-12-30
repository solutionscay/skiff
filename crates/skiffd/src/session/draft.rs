//! The person's draft: text they typed into a session that no Enter sent
//! yet, read from their keys as skiffd passes them on. It reads no screen,
//! so it is the same for every program in front (#305).

/// What skiffd knows of the line a person types into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Line {
    /// This many characters typed and not sent. 0: no draft.
    Chars(usize),
    /// As `Chars`, and the last key typed was `\`: an Enter after it can
    /// add a line instead of sending (Claude Code, a shell).
    Backslash(usize),
    /// A key whose effect on the line skiffd cannot know went in: a cursor
    /// key, Tab, Ctrl+U, a paste. It counts as a draft until the next Enter.
    Unknown,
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
    /// Unmodified Left, Right, Home or End.
    Move,
    /// A focus or mouse report: no key.
    Report,
    /// Anything else: its effect on the line is not known.
    Other,
}

impl Line {
    pub(super) const EMPTY: Line = Line::Chars(0);

    /// The person has a draft, or may have one.
    pub(super) fn draft(self) -> bool {
        self != Line::EMPTY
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
    pub(super) fn keys(self, data: &[u8], paste: bool) -> Line {
        let mut line = self;
        let mut rest = data;
        while !rest.is_empty() {
            let (len, key) = next_key(rest);
            // A client can mark a paste even when the PTY uses no brackets.
            line = line.apply(if paste && key == Key::Delete { Key::Other } else { key });
            rest = &rest[len.max(1)..];
        }
        line
    }

    /// The line after a program's input `data` (`skiff send`, a resume
    /// command). Its text is not the person's; its Enter sends the line,
    /// with whatever the person had in it.
    pub(super) fn program(self, data: &[u8]) -> Line {
        let mut line = self;
        let mut rest = data;
        while !rest.is_empty() {
            let (len, key) = next_key(rest);
            if key == Key::Enter {
                line = Line::EMPTY;
            }
            rest = &rest[len.max(1)..];
        }
        line
    }

    fn apply(self, key: Key) -> Line {
        use Line::{Backslash, Chars, Unknown};
        match (self, key) {
            (_, Key::Report) => self,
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
            (Chars(0), Key::Esc | Key::Move) => Line::EMPTY,
            // Delete has nothing to remove on an empty line. On a draft
            // we cannot count it as a Backspace or assume what it removed.
            (Chars(0), Key::Delete) => Line::EMPTY,
            _ => Unknown,
        }
    }
}

/// The first key in `data`, and its length in bytes.
fn next_key(data: &[u8]) -> (usize, Key) {
    match data[0] {
        b'\r' | b'\n' => (1, Key::Enter),
        0x7f | 0x08 => (1, Key::Erase),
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

/// A key that starts with Esc: a lone Esc, Alt with a key, a CSI or SS3
/// sequence, a bracketed paste, or a focus or mouse report.
fn escape(data: &[u8]) -> (usize, Key) {
    const PASTE_START: &[u8] = b"\x1b[200~";
    const PASTE_END: &[u8] = b"\x1b[201~";
    if data.starts_with(PASTE_START) {
        let body = &data[PASTE_START.len()..];
        let len = match body.windows(PASTE_END.len()).position(|w| w == PASTE_END) {
            Some(at) => PASTE_START.len() + at + PASTE_END.len(),
            None => data.len(),
        };
        return (len, Key::Other);
    }
    match data {
        [0x1b, b'[' | b'O', b'C' | b'D' | b'H' | b'F', ..] => return (3, Key::Move),
        [0x1b, b'[', b'1' | b'4' | b'7' | b'8', b'~', ..] => return (4, Key::Move),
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
        return (data.len().min(6), Key::Report);
    }
    let mut end = 2;
    while end < data.len() && (0x20..=0x3f).contains(&data[end]) {
        end += 1;
    }
    let Some(&last) = data.get(end) else { return (data.len(), Key::Other) };
    let len = end + 1;
    let params = &data[2..end];
    if params.first() == Some(&b'<') && (last == b'M' || last == b'm') {
        return (len, Key::Report);
    }
    if last != b'u' {
        return (len, Key::Other);
    }
    let text = std::str::from_utf8(params).unwrap_or("");
    let mut fields = text.split(';');
    let code = fields.next().and_then(|c| c.split(':').next()).and_then(|c| c.parse::<u32>().ok());
    let mods = fields.next().and_then(|m| m.split(':').next()).map_or(Some(1), |m| m.parse::<u32>().ok());
    let key = match (code, mods) {
        (Some(13), Some(1)) => Key::Enter,
        (Some(127 | 8), Some(1)) => Key::Erase,
        (Some(27), Some(1)) => Key::Esc,
        (Some(99), Some(5)) => Key::Cancel,
        (Some(c), Some(1)) if c >= 0x20 && char::from_u32(c).is_some_and(|c| !c.is_control()) => {
            Key::Text { chars: 1, backslash: c == u32::from(b'\\') }
        }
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

    /// #305: a key whose effect skiffd cannot know counts as a draft until
    /// the next Enter, and a Backspace does not take it back.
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
