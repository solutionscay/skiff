//! A text field: the caret, the selection, the keys and the mouse, as a web
//! view's `<input>` and `<textarea>` give them to the desktop app.
use std::ops::Range;

use gpui::{
    Div, Font, FontWeight, Hsla, Modifiers, ParentElement, Pixels, Styled, TextRun, Window, div,
    font, prelude::FluentBuilder, px, rgb,
};

/// A field's text with its caret and the other end of its selection, as
/// byte offsets. `multiline`: Enter adds a line, and Up and Down move.
#[derive(Default, Clone)]
pub struct Field {
    pub text: String,
    pub caret: usize,
    pub anchor: usize,
    pub multiline: bool,
}

/// What a key did in a field.
#[derive(PartialEq)]
pub enum Typed {
    /// The field used the key.
    Used,
    /// The key is not the field's: Enter in a one-line field, Escape, Tab.
    Passed,
    /// The field wants the clipboard's text.
    Paste,
    /// The field puts this text on the clipboard.
    Copy(String),
}

/// How a field's text is drawn, for the caret and the mouse.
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

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl Field {
    /// The caret after the text.
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            caret: text.len(),
            anchor: text.len(),
            text,
            multiline: false,
        }
    }

    /// The whole text selected: the next typed character replaces it.
    pub fn selected(text: impl Into<String>) -> Self {
        let mut f = Self::new(text);
        f.anchor = 0;
        f
    }

    pub fn lines(text: impl Into<String>) -> Self {
        let mut f = Self::new(text);
        f.multiline = true;
        f.caret = 0;
        f.anchor = 0;
        f
    }

    pub fn set(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.caret = self.text.len().min(self.caret);
        self.anchor = self.caret;
    }

    pub fn selection(&self) -> Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
    }

    /// Typed or pasted text takes the selection's place. A one-line field keeps one line.
    pub fn insert(&mut self, typed: &str) {
        let typed = if self.multiline {
            typed.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            typed.replace(['\r', '\n'], " ")
        };
        let sel = self.selection();
        self.text.replace_range(sel.clone(), &typed);
        self.caret = sel.start + typed.len();
        self.anchor = self.caret;
    }

    fn prev(&self, at: usize) -> usize {
        self.text[..at]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn next(&self, at: usize) -> usize {
        self.text[at..]
            .chars()
            .next()
            .map_or(self.text.len(), |c| at + c.len_utf8())
    }

    /// The start of the word before `at`, as Ctrl+Left goes.
    fn word_left(&self, mut at: usize) -> usize {
        while at > 0 && !is_word(self.text[..at].chars().next_back().unwrap_or(' ')) {
            at = self.prev(at);
        }
        while at > 0 && is_word(self.text[..at].chars().next_back().unwrap_or(' ')) {
            at = self.prev(at);
        }
        at
    }

    fn word_right(&self, mut at: usize) -> usize {
        let n = self.text.len();
        while at < n && !is_word(self.text[at..].chars().next().unwrap_or(' ')) {
            at = self.next(at);
        }
        while at < n && is_word(self.text[at..].chars().next().unwrap_or(' ')) {
            at = self.next(at);
        }
        at
    }

    fn line_start(&self, at: usize) -> usize {
        self.text[..at].rfind('\n').map_or(0, |i| i + 1)
    }

    fn line_end(&self, at: usize) -> usize {
        self.text[at..]
            .find('\n')
            .map_or(self.text.len(), |i| at + i)
    }

    /// The same column one line up or down. `None`: no such line.
    fn vertical(&self, down: bool) -> Option<usize> {
        let start = self.line_start(self.caret);
        let column = self.text[start..self.caret].chars().count();
        let line = if down {
            let end = self.line_end(self.caret);
            (end < self.text.len()).then_some(end + 1)?
        } else {
            (start > 0).then(|| self.line_start(start - 1))?
        };
        let end = self.line_end(line);
        Some(
            self.text[line..end]
                .char_indices()
                .nth(column)
                .map_or(end, |(i, _)| line + i),
        )
    }

    /// The word around `at`, for a double-click.
    pub fn select_word(&mut self, at: usize) {
        let at = at.min(self.text.len());
        let mut start = at;
        while start > 0 && is_word(self.text[..start].chars().next_back().unwrap_or(' ')) {
            start = self.prev(start);
        }
        let mut end = at;
        while end < self.text.len() && is_word(self.text[end..].chars().next().unwrap_or(' ')) {
            end = self.next(end);
        }
        self.anchor = start;
        self.caret = end;
    }

    fn go(&mut self, to: usize, extend: bool) {
        self.caret = to;
        if !extend {
            self.anchor = to;
        }
    }

    fn delete(&mut self, range: Range<usize>) {
        self.text.replace_range(range.clone(), "");
        self.caret = range.start;
        self.anchor = range.start;
    }

    /// A key of the field. `key` is GPUI's lower-case key name.
    pub fn key(&mut self, key: &str, m: Modifiers) -> Typed {
        let word = m.control || m.alt;
        let sel = self.selection();
        let any = !sel.is_empty();
        // The system's shortcuts: Ctrl, and Ctrl+Shift for copy and paste as in a terminal app.
        if (m.control || m.platform) && !m.alt {
            match key {
                "a" => {
                    self.select_all();
                    return Typed::Used;
                }
                "c" if any => return Typed::Copy(self.text[sel].to_owned()),
                "x" if any => {
                    let cut = self.text[sel.clone()].to_owned();
                    self.delete(sel);
                    return Typed::Copy(cut);
                }
                "c" | "x" => return Typed::Used,
                "v" => return Typed::Paste,
                _ => {}
            }
        }
        match key {
            "left" if any && !m.shift && !word => self.go(sel.start, false),
            "right" if any && !m.shift && !word => self.go(sel.end, false),
            "left" if word => self.go(self.word_left(self.caret), m.shift),
            "right" if word => self.go(self.word_right(self.caret), m.shift),
            "left" => self.go(self.prev(self.caret), m.shift),
            "right" => self.go(self.next(self.caret), m.shift),
            "home" if m.control => self.go(0, m.shift),
            "end" if m.control => self.go(self.text.len(), m.shift),
            "home" => self.go(self.line_start(self.caret), m.shift),
            "end" => self.go(self.line_end(self.caret), m.shift),
            "up" | "down" if self.multiline => {
                let to = self.vertical(key == "down").unwrap_or(if key == "down" {
                    self.text.len()
                } else {
                    0
                });
                self.go(to, m.shift);
            }
            "backspace" | "delete" if any => self.delete(sel),
            "backspace" => {
                let from = if word {
                    self.word_left(self.caret)
                } else {
                    self.prev(self.caret)
                };
                self.delete(from..self.caret);
            }
            "delete" => {
                let to = if word {
                    self.word_right(self.caret)
                } else {
                    self.next(self.caret)
                };
                self.delete(self.caret..to);
            }
            "enter" if self.multiline => self.insert("\n"),
            _ => return Typed::Passed,
        }
        Typed::Used
    }

    /// The byte offset at `x`, `y` from the top left of the text, drawn with `look`.
    pub fn index_at(&self, x: Pixels, y: Pixels, look: Look, window: &Window) -> usize {
        let line_no = if self.multiline {
            (f32::from(y) / look.line_height()).floor().max(0.) as usize
        } else {
            0
        };
        let mut start = 0;
        for _ in 0..line_no {
            match self.text[start..].find('\n') {
                Some(i) => start += i + 1,
                None => return self.text.len(),
            }
        }
        let end = self.line_end(start);
        let line = &self.text[start..end];
        if line.is_empty() {
            return start;
        }
        let run = TextRun {
            len: line.len(),
            font: look.face(),
            color: Hsla::default(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped =
            window
                .text_system()
                .shape_line(line.to_owned().into(), px(look.size), &[run], None);
        start + shaped.closest_index_for_x(x)
    }

    /// One line of the field: the text before the selection, the selection, the text after.
    fn show_line(
        &self,
        range: Range<usize>,
        focused: bool,
        ink: u32,
        select: Hsla,
        caret: u32,
    ) -> Div {
        let sel = self.selection();
        let (a, b) = (
            sel.start.clamp(range.start, range.end),
            sel.end.clamp(range.start, range.end),
        );
        let lit =
            focused && sel.start < sel.end && sel.start <= range.end && sel.end >= range.start;
        let caret_here = focused && self.caret >= range.start && self.caret <= range.end;
        let bar = || div().w(px(1.)).h_full().flex_none().bg(rgb(caret));
        let part = |r: Range<usize>| div().flex_none().child(self.text[r].to_owned());
        let mut row = div()
            .flex()
            .flex_none()
            .whitespace_nowrap()
            .text_color(rgb(ink));
        row = row.child(part(range.start..a));
        if caret_here && self.caret == a && (a == b || self.caret <= self.anchor) {
            row = row.child(bar());
        }
        if lit && a < b {
            row = row.child(part(a..b).bg(select));
        } else if lit && a == b && range.start == range.end {
            // An empty line inside the selection shows a sliver of it.
            row = row.child(div().w(px(4.)).h_full().bg(select));
        }
        if caret_here && self.caret == b && a != b && self.caret > self.anchor {
            row = row.child(bar());
        }
        row.child(part(b..range.end))
    }

    /// The field's text with its selection and caret. `focused`: it has the keys.
    pub fn show(&self, look: Look, focused: bool, ink: u32, select: Hsla, caret: u32) -> Div {
        let height = look.line_height();
        let styled = |d: Div| {
            d.h(px(height))
                .line_height(px(height))
                .text_size(px(look.size))
                .when(look.mono, |d| d.font_family("JetBrains Mono"))
                .when(look.medium, |d| d.font_weight(FontWeight::MEDIUM))
        };
        if !self.multiline {
            return styled(self.show_line(0..self.text.len(), focused, ink, select, caret));
        }
        let mut col = div().flex().flex_col().flex_none();
        let mut start = 0;
        loop {
            let end = self.line_end(start);
            col = col.child(styled(self.show_line(
                start..end,
                focused,
                ink,
                select,
                caret,
            )));
            if end >= self.text.len() {
                break;
            }
            start = end + 1;
        }
        col
    }

    /// The caret's line, for a multi-line field that scrolls to it.
    pub fn caret_line(&self) -> usize {
        self.text[..self.caret].matches('\n').count()
    }
}
