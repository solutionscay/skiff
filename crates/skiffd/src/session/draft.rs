//! Count the person's unsent characters. Terminal framing never contributes
//! to the count. No text is stored.

use crate::screen::{Edit, Screen};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
pub(super) struct Draft {
    chars: usize,
    #[serde(default)]
    last_esc: bool,
    paste: Paste,
    #[serde(skip)]
    edit: Edit,
}

// A bracketed paste can span writes, including inside either delimiter.
#[derive(Clone, Copy, Default, Serialize, Deserialize)]
enum Paste {
    #[default]
    Outside,
    Opening(usize),
    Body(usize),
}

const START: &[u8] = b"\x1b[200~";
const END: &[u8] = b"\x1b[201~";

impl Draft {
    pub(super) fn active(self) -> bool {
        self.chars != 0
    }

    pub(super) fn settle(&mut self, screen: &mut Screen) {
        if matches!(self.paste, Paste::Outside) {
            let edit = std::mem::take(&mut self.edit);
            if let Some(n) = screen.input_count(edit, self.active()) {
                self.chars = n;
            }
        }
    }

    /// None means the entire write consisted of terminal reports.
    pub(super) fn input(mut self, mut data: &[u8], paste: bool) -> Option<Self> {
        if paste {
            self.last_esc = false;
            self.edit = Edit::Key;
            self.chars += characters(data);
            return Some(self);
        }
        let mut person = false;
        while !data.is_empty() {
            match self.paste {
                Paste::Body(mut matched) => {
                    person = true;
                    let byte = data[0];
                    data = &data[1..];
                    if byte == END[matched] {
                        matched += 1;
                    } else {
                        // A partial delimiter was literal pasted text.
                        self.chars += matched;
                        matched = usize::from(byte == END[0]);
                        if matched == 0 && byte & 0xc0 != 0x80 {
                            self.chars += 1;
                        }
                    }
                    self.paste = if matched == END.len() { Paste::Outside } else { Paste::Body(matched) };
                    continue;
                }
                Paste::Opening(n) => {
                    self.paste = Paste::Outside;
                    let suffix = &START[n..];
                    if let Some(rest) = data.strip_prefix(suffix) {
                        self.paste = Paste::Body(0);
                        data = rest;
                        person = true;
                        continue;
                    }
                    if suffix.starts_with(data) {
                        self.paste = Paste::Opening(n + data.len());
                        return Some(self);
                    }
                    // Another CSI sequence shared the prefix.
                    let (len, _) = sequence(data);
                    data = &data[len..];
                    person = true;
                    continue;
                }
                Paste::Outside => {}
            }

            let (len, action) = match data[0] {
                b'\r' | b'\n' => (1, Action::Submit),
                3 | 21 => (1, Action::Clear),
                8 | 127 => (1, Action::Backspace),
                27 if data.starts_with(START) => {
                    self.paste = Paste::Body(0);
                    (START.len(), Action::Ignore)
                }
                27 if data.len() >= 2 && START.starts_with(data) => {
                    self.last_esc = false;
                    self.edit = Edit::Key;
                    self.paste = Paste::Opening(data.len());
                    return Some(self);
                }
                27 => escape(data),
                0..=31 => (1, Action::Ignore),
                _ => {
                    let len = data.iter().position(|&b| b < 32 || b == 127).unwrap_or(data.len());
                    (len, Action::Add(characters(&data[..len])))
                }
            };
            data = &data[len..];
            match action {
                Action::Report => continue,
                Action::Esc if self.last_esc => self.chars = 0,
                Action::Clear | Action::Submit => self.chars = 0,
                Action::Backspace => self.chars = self.chars.saturating_sub(1),
                Action::Add(n) => self.chars += n,
                Action::Esc | Action::Ignore => {}
            }
            self.edit = match action {
                Action::Submit => Edit::Submit,
                Action::Backspace | Action::Clear if self.chars == 0 => Edit::Cleared,
                _ => Edit::Key,
            };
            self.last_esc = matches!(action, Action::Esc);
            person = true;
        }
        person.then_some(self)
    }
}

/// Count UTF-8 leading bytes so a character split across writes counts once.
fn characters(data: &[u8]) -> usize {
    data.iter().filter(|&&b| b & 0xc0 != 0x80).count()
}

enum Action {
    Add(usize),
    Backspace,
    Esc,
    Clear,
    Submit,
    Ignore,
    Report,
}

fn escape(data: &[u8]) -> (usize, Action) {
    match data.get(1) {
        None => (1, Action::Esc),
        // Two presses can arrive together. Leave sequence prefixes intact.
        Some(27) if data.len() == 2 => (1, Action::Esc),
        Some(27) => (1, Action::Ignore),
        Some(b'[') if data.starts_with(b"\x1b[M") && data.len() >= 6 => (6, Action::Report),
        Some(b'[') => {
            let (len, action) = sequence(&data[2..]);
            (len + 2, action)
        }
        Some(b'O') => (data.len().min(3), Action::Ignore), // SS3
        // OSC and DCS replies end at BEL or ST.
        Some(b']' | b'P') => {
            let end = data.iter().enumerate().skip(2).find_map(|(i, &b)| match b {
                7 => Some(i + 1),
                b'\\' if data[i - 1] == 27 => Some(i + 1),
                _ => None,
            });
            (end.unwrap_or(data.len()), Action::Ignore)
        }
        _ => (data.len().min(2), Action::Ignore),
    }
}

/// CSI ends at the first final byte. Skip navigation and function
/// keys as a class, independent of their parameters.
fn sequence(body: &[u8]) -> (usize, Action) {
    let n = body.iter().take_while(|&&b| (0x20..=0x3f).contains(&b)).count();
    let Some(&last) = body.get(n) else { return (n, Action::Ignore) };
    let params = &body[..n];
    let action = match (params, last) {
        (b"", b'I' | b'O') | ([b'<', ..], b'M' | b'm') => Action::Report,
        (_, b'u') => kitty(params).unwrap_or(Action::Ignore),
        _ => Action::Ignore,
    };
    (n + 1, action)
}

/// Kitty CSI u carries a Unicode code point, modifiers and an event type.
fn kitty(params: &[u8]) -> Option<Action> {
    let mut fields = std::str::from_utf8(params).ok()?.split(';');
    let code = fields.next()?.split(':').next()?.parse::<u32>().ok()?;
    let mut mods = fields.next().unwrap_or("1").split(':');
    // Modifier bits are encoded plus one. Ignore Caps Lock and Num Lock.
    let flags = mods.next()?.parse::<u16>().ok()?.checked_sub(1)? & 63;
    match mods.next().unwrap_or("1") {
        "3" => return Some(Action::Report),
        "1" | "2" => {}
        _ => return None,
    }
    let ch = char::from_u32(code)?;
    Some(match (flags, ch) {
        (0, '\r' | '\n') => Action::Submit,
        (4, 'c' | 'u') => Action::Clear,
        (0, '\x08' | '\x7f') => Action::Backspace,
        (_, '\u{e000}'..='\u{f8ff}') => Action::Ignore,
        (0 | 1, _) if !ch.is_control() => Action::Add(1),
        _ => Action::Ignore,
    })
}

#[cfg(test)]
mod tests {
    use super::Draft;

    #[test]
    fn consecutive_esc_clears_the_draft() {
        let draft = Draft::default().input(b"text", false).unwrap();
        let first = draft.input(b"\x1b", false).unwrap();
        assert!(!first.input(b"\x1b", false).unwrap().active());
        assert!(!draft.input(b"\x1b\x1b", false).unwrap().active());
        // A key release between presses is a report, not a person key.
        assert!(!first.input(b"\x1b[27;1:3u\x1b", false).unwrap().active());
    }

    #[test]
    fn single_esc_keeps_the_draft() {
        let draft = Draft::default().input(b"text", false).unwrap();
        let first = draft.input(b"\x1b", false).unwrap();
        assert_eq!(first.chars, 4);
        assert_eq!(first.input(b"\x1b[3;1R", false).unwrap().chars, 4);
        for key in [&b"\x1b[A"[..], b"\x1bOH", b"\x1b[27u", b"\t", b"x"] {
            let edited = first.input(key, false).unwrap();
            assert!(edited.input(b"\x1b", false).unwrap().active(), "{key:?}");
        }
        let pasted = first.input(b"x", true).unwrap();
        assert_eq!(pasted.input(b"\x1b", false).unwrap().chars, 5);
    }

    #[test]
    fn count_person_characters() {
        let mut d = Draft::default();
        for (input, count) in [
            ("é 🙂", 3), ("\x7f\x08", 1), ("\x7f\x7f", 0), ("\\\r", 0),
            ("abc\x03", 0), ("abc\x15", 0), ("\x1b[97u\x1b[98;2u", 2),
            ("\x1b[127u", 1), ("\x1b[117;5u", 0),
        ] {
            d = d.input(input.as_bytes(), false).unwrap();
            assert_eq!(d.chars, count, "{input:?}");
        }
    }

    #[test]
    fn other_input_preserves_the_count() {
        for count in [0, 2] {
            let mut d = Draft { chars: count, ..Draft::default() };
            for bytes in [
                &b"\x1b[A\x1b[B\x1b[C\x1b[D\t\x1b"[..], b"\x1bOH\x1bOF\x1b[3~\x1b[15~\x01\x05\x0c",
                b"\x1b[I\x1b[<64;10;5M\x1b[M !!\x1b[O", b"\x1b[2;4R\x1b[?1;2c\x1b]11;rgb:1/2/3\x07",
                b"\x1b[13;1:3u\x1b[97;1:3u\x1b[57352u\x1b[97;5u",
            ] {
                d = d.input(bytes, false).unwrap_or(d);
                assert_eq!(d.chars, count, "{bytes:?}");
            }
        }
    }

    #[test]
    fn paste_counts_payload_only() {
        let mut d = Draft::default().input(b"", true).unwrap();
        assert!(!d.active());
        d = d.input("é\n".as_bytes(), true).unwrap();
        for bytes in [&b"\x1b[20"[..], b"0~", b"x\r\x1b[20", b"1~\x1b[200~\x1b[201~"] {
            d = d.input(bytes, false).unwrap();
        }
        assert_eq!(d.chars, 4);
        assert!(!d.input(b"\x7f\x7f\x7f\x7f", false).unwrap().active());
    }
}
