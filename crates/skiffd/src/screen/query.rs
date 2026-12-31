//! Match answers to the kinds of queries observed by the headless terminal.
//! No keyboard data or answer payload is kept in the outstanding list.

pub(crate) const MAX_QUERIES: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Query {
    Primary,
    Secondary,
    Keyboard,
    Status,
    Cursor,
    Mode(bool, u16),
    Pixels,
    Cells,
    Color(usize),
    // VTE emits the same UnansweredQuery for XTVERSION and DECRQSS.
    Dcs,
}

impl Query {
    /// One complete reply and the bytes after it.
    pub(crate) fn parse(data: &[u8]) -> Option<(Self, &[u8])> {
        let (&kind, body) = data.strip_prefix(b"\x1b")?.split_first()?;
        if kind == b'[' {
            let end = body.iter().position(|b| (0x40..=0x7e).contains(b))?;
            let params = &body[..end];
            let numbers = |p: &[u8]| {
                p.split(|&b| b == b';')
                    .all(|n| !n.is_empty() && n.iter().all(u8::is_ascii_digit))
            };
            let pair = |p: &[u8]| numbers(p) && p.iter().filter(|&&b| b == b';').count() == 1;
            let query = match (body[end], params) {
                (b'c', [b'?', p @ ..]) if numbers(p) => Self::Primary,
                (b'c', [b'>', p @ ..]) if numbers(p) => Self::Secondary,
                (b'u', [b'?', p @ ..]) if numbers(p) => Self::Keyboard,
                (b'n', b"0") => Self::Status,
                (b'R', p) if pair(p) => Self::Cursor,
                (b't', [b'4', b';', p @ ..]) if pair(p) => Self::Pixels,
                (b't', [b'8', b';', p @ ..]) if pair(p) => Self::Cells,
                (b'y', [p @ .., b';', b'0'..=b'4', b'$']) => {
                    let mode = p.strip_prefix(b"?").unwrap_or(p);
                    Self::Mode(
                        p.starts_with(b"?"),
                        std::str::from_utf8(mode).ok()?.parse().ok()?,
                    )
                }
                _ => return None,
            };
            return Some((query, &body[end + 1..]));
        }
        if !matches!(kind, b']' | b'P') {
            return None;
        }
        let end = body.iter().position(|b| !matches!(b, 0x20..=0x7e))?;
        let rest = &body[end..];
        let rest = if kind == b']' && rest.starts_with(b"\x07") {
            &rest[1..]
        } else {
            rest.strip_prefix(b"\x1b\\")?
        };
        let text = std::str::from_utf8(&body[..end]).ok()?;
        let query = if kind == b']' {
            let (prefix, color) = text.split_once(";rgb:")?;
            let mut channels = color.split('/');
            for _ in 0..3 {
                let c = channels.next()?;
                if !(1..=4).contains(&c.len()) || !c.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return None;
                }
            }
            if channels.next().is_some() {
                return None;
            }
            Self::Color(match prefix {
                "10" => 256,
                "11" => 257,
                "12" => 258,
                _ => prefix.strip_prefix("4;")?.parse::<u8>().ok()? as usize,
            })
        } else if text.starts_with("1$r") || text.starts_with("0$r") || text.starts_with(">|") {
            Self::Dcs
        } else {
            return None;
        };
        Some((query, rest))
    }
}
