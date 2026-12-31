//! Read a settled prompt without knowing the foreground program.
use super::Screen;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::{TermMode, cell::Flags};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Input {
    due: Option<Instant>,
    osc: usize,
    mark: Option<Point>,
    empty: Option<Row>,
    visible: bool,
}

/// What happened since the last settled frame.
#[derive(Clone, Copy, Default)]
pub(crate) enum Edit {
    #[default]
    Idle,
    Key,
    Cleared,
    Submit,
}

struct Row {
    line: Line,
    col: usize,
    cells: Vec<Option<char>>,
    alt: bool,
}

impl Screen {
    // The emulator reports 133;A but not B. Advance up to each prompt
    // marker so a following echo in the same read cannot move the mark.
    pub(super) fn advance(&mut self, bytes: &[u8]) {
        const PREFIX: &[u8] = b"\x1b]133;";
        if self.input.osc == 0 && !bytes.contains(&b']') && !bytes.ends_with(b"\x1b") {
            self.parser.advance(&mut self.term, bytes);
            return;
        }
        let mut start = 0;
        for (i, &byte) in bytes.iter().enumerate() {
            if self.input.osc == PREFIX.len() {
                self.parser.advance(&mut self.term, &bytes[start..i]);
                start = i;
                match byte {
                    b'B' if self.sync_due().is_none() => self.input.mark = Some(self.term.grid().cursor.point),
                    b'A'..=b'D' => self.input.mark = None,
                    _ => {}
                }
                self.input.osc = 0;
            }
            if byte == PREFIX[self.input.osc] {
                self.input.osc += 1;
            } else {
                self.input.osc = usize::from(byte == 27);
            }
        }
        self.parser.advance(&mut self.term, &bytes[start..]);
    }

    pub(crate) fn input_changed(&mut self) {
        self.input.due = Some(Instant::now() + Duration::from_millis(400));
    }

    pub(crate) fn input_due(&self) -> Option<Instant> {
        self.input.due.filter(|_| self.sync_due().is_none())
    }

    pub(crate) fn take_input_due(&mut self, now: Instant) -> bool {
        self.sync_due().is_none() && self.input.due.take_if(|due| *due <= now).is_some()
    }

    fn input_cursor(&self) -> Option<Point> {
        let grid = self.term.grid();
        if self.term.mode().contains(TermMode::SHOW_CURSOR) {
            return Some(grid.cursor.point);
        }
        let mut cursor = None;
        for y in grid.screen_lines().saturating_sub(10)..grid.screen_lines() {
            let line = Line(y as i32);
            let inverse = |x| grid[line][Column(x)].flags.contains(Flags::INVERSE);
            for x in 0..grid.columns() {
                if inverse(x) && (x == 0 || !inverse(x - 1)) && (x + 1 == grid.columns() || !inverse(x + 1)) {
                    if cursor.is_some() {
                        return None;
                    }
                    cursor = Some(Point::new(line, Column(x)));
                }
            }
        }
        cursor
    }

    /// None leaves the key count in charge, including for an unobserved
    /// prompt or an editor that has never echoed the person's text.
    pub(crate) fn input_count(&mut self, edit: Edit, active: bool) -> Option<usize> {
        let cursor = self.input_cursor()?;
        let grid = self.term.grid();
        let cells: Vec<_> = (0..grid.columns()).map(|x| {
            let cell = &grid[cursor.line][Column(x)];
            if cell.flags.intersects(Flags::DIM | Flags::ITALIC | Flags::WIDE_CHAR_SPACER)
                || matches!(cell.c, '\0' | '\u{2500}'..='\u{257f}') {
                ' '
            } else {
                cell.c
            }
        }).collect();
        let alt = self.alt();
        let input = &mut self.input;
        let count = if let Some(mark) = input.mark.filter(|m| m.line == cursor.line) {
            cells.iter().skip(mark.column.0).filter(|c| !c.is_whitespace()).count()
        } else {
            input.compare(cursor, cells, alt, edit, active)?
        };
        if count == 0 && active && !input.visible {
            return None;
        }
        input.visible = count != 0;
        Some(count)
    }
}

impl Input {
    fn compare(&mut self, cursor: Point, cells: Vec<char>, alt: bool, edit: Edit, active: bool) -> Option<usize> {
        let (line, col) = (cursor.line, cursor.column.0);
        let idle = matches!(edit, Edit::Idle);
        let baseline = self.empty.as_ref();
        // An Enter that leaves the same text in place need not be a submit.
        // A program can also return to a different prompt on its own, e.g.
        // when a timed read expires and the shell redraws its prompt.
        let new_prompt = match (baseline, edit) {
            (None, _) => !active && !matches!(edit, Edit::Key),
            (Some(base), Edit::Submit) => line != base.line || col <= base.col,
            (Some(base), Edit::Idle) if !active => base.col != col || base.alt != alt,
            (Some(base), Edit::Idle) if self.visible => {
                line != base.line && base.alt == alt
                    && cells[col..].iter().all(|c| c.is_whitespace())
                    && base.cells.iter().zip(&cells).take(col.min(base.col))
                        .any(|(old, c)| old.is_some_and(|v| v != *c))
            }
            _ => false,
        };
        if new_prompt {
            self.empty = Some(Row { line, col, cells: cells.into_iter().map(Some).collect(), alt });
            return Some(0);
        }
        let base = self.empty.as_mut()?;
        if base.alt != alt || base.cells.len() != cells.len() {
            return None;
        }
        if idle && !active {
            // Mask counters and spinners that change without a person's key.
            for (old, c) in base.cells.iter_mut().zip(cells) {
                if *old != Some(c) {
                    *old = None;
                }
            }
            return Some(0);
        }
        // An advancing cursor can overwrite an idle placeholder. When
        // history puts the cursor at the start, compare the whole suffix.
        let count = cells.iter().enumerate().skip(base.col).filter(|&(i, c)| {
            !c.is_whitespace() && (i < col || base.cells[i].is_some_and(|old| old != *c))
        }).count();
        Some(count)
    }
}

#[cfg(test)]
mod tests {
    use super::{Edit, Screen};

    #[test]
    fn mark_precedes_echo_in_same_read() {
        let mut s = Screen::new(48, 4);
        s.feed(b"$ \x1b]13");
        s.feed(b"3;B\x07abc\x1b[2mghost\x1b[0;3mhint\x1b[0m");
        assert_eq!(s.input_count(Edit::Idle, false), Some(3));
        s.feed(b"\r$ \x1b[K");
        assert_eq!(s.input_count(Edit::Idle, true), Some(0));
        s.feed(b"\x1b]133;C\x07output");
        assert_eq!(s.input_count(Edit::Key, true), None);
    }

    #[test]
    fn history_at_inverse_cursor_and_program_clear() {
        let mut s = Screen::new(48, 4);
        s.feed(b"\x1b[?25l> \x1b[7m \x1b[0m");
        assert_eq!(s.input_count(Edit::Idle, false), Some(0));
        s.feed(b"\r> \x1b[7mh\x1b[0mistory");
        assert_eq!(s.input_count(Edit::Key, false), Some(7));
        s.feed(b"\r> \x1b[K\x1b[7m \x1b[0m");
        assert_eq!(s.input_count(Edit::Idle, true), Some(0));
        s.feed(b"\x1b[7m   \x1b[0m");
        assert_eq!(s.input_count(Edit::Key, true), None);
    }

    #[test]
    fn idle_changes_do_not_make_drafts_or_hide_echo() {
        let mut s = Screen::new(48, 4);
        s.feed(b"> hint 1\r> ");
        assert_eq!(s.input_count(Edit::Idle, false), Some(0));
        s.feed(b"\r> wait 2\r> ");
        assert_eq!(s.input_count(Edit::Idle, false), Some(0));
        s.feed(b"\r> wait 3\r> ");
        assert_eq!(s.input_count(Edit::Key, false), Some(0));
        assert_eq!(s.input_count(Edit::Key, true), None, "no echo");
        s.feed(b"x");
        assert_eq!(s.input_count(Edit::Key, true), Some(1));
        s.feed(b"\r\nlonger$ ");
        assert_eq!(s.input_count(Edit::Idle, true), Some(0));
    }
}
