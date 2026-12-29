use alacritty_terminal::{
    Term,
    event::VoidListener,
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point as CellPoint, Side},
    selection::{Selection, SelectionType},
    term::{cell::Flags, color::Colors, viewport_to_point},
    vte::ansi::{Color, CursorShape, Processor, Rgb},
};
use gpui::{App, Bounds, Font, Pixels, Point, TextRun, Window, fill, point, px, rgb, size};
use skiff_core::session::{Role, SessionInfo};

use crate::theme::TermColors;

/// The desktop terminal: 14px JetBrains Mono, line height 1.3.
pub const FONT_SIZE: f32 = 14.;
/// The line height of a text size: 1.3 times it, on a whole pixel.
pub fn line_of(size: f32) -> f32 {
    (size * 1.3).round()
}

#[derive(Clone, Copy, PartialEq)]
pub struct GridSize(pub u16, pub u16);
impl GridSize {
    /// The size with 2 columns and 1 line at least: the smallest grid the terminal can hold.
    pub fn usable(self) -> Self {
        Self(self.0.max(2), self.1.max(1))
    }
}

impl Dimensions for GridSize {
    fn columns(&self) -> usize {
        self.0.into()
    }
    fn screen_lines(&self) -> usize {
        self.1.into()
    }
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }
}

pub struct Screen {
    pub info: SessionInfo,
    pub term: Term<VoidListener>,
    parser: Processor,
    pub bounds: Bounds<Pixels>,
    pub caret: Bounds<Pixels>,
    pub requested: Option<GridSize>,
    pub exited: bool,
    pub wheel: f32,
    /// This pane's own text size. `None`: the app's.
    pub own_px: Option<f32>,
    /// The text size and the cell width the pane is drawn with.
    pub px: f32,
    pub cell: Pixels,
    pub timer: Option<std::time::Instant>,
    /// On the glass: the color this pane's text is measured on. `None`: the pane is solid.
    pub glass: Option<u32>,
    /// The text the find bar looks for, in lower case. Its matches on screen are lit.
    pub found: Vec<char>,
}

impl Screen {
    pub fn new(info: SessionInfo) -> Self {
        let size = GridSize(info.cols, info.rows).usable();
        Self {
            info,
            term: Term::new(Default::default(), &size, VoidListener),
            parser: Processor::new(),
            bounds: Default::default(),
            caret: Default::default(),
            requested: None,
            exited: false,
            wheel: 0.,
            own_px: None,
            px: FONT_SIZE,
            cell: px(8.4),
            timer: None,
            glass: None,
            found: Vec::new(),
        }
    }

    /// Every line the terminal holds, scrollback too.
    fn text(&self) -> String {
        use alacritty_terminal::{
            grid::Dimensions,
            index::{Column, Point as GridPoint},
        };
        let g = self.term.grid();
        self.term.bounds_to_string(
            GridPoint::new(g.topmost_line(), Column(0)),
            GridPoint::new(g.bottommost_line(), g.last_column()),
        )
    }

    /// The terminal holds text: the command printed something.
    pub fn printed(&self) -> bool {
        !self.text().trim().is_empty()
    }

    /// The program `sh` could not find, from its message: dash, bash and busybox word it apart.
    pub fn not_found(&self) -> Option<String> {
        self.text().lines().find_map(|l| {
            let at = l
                .find(": not found")
                .or_else(|| l.find(": command not found"))?;
            l[..at]
                .rsplit(|c: char| c.is_whitespace() || c == ':')
                .next()
                .filter(|w| !w.is_empty())
                .map(str::to_owned)
        })
    }

    pub fn term_size(&self) -> (u16, u16) {
        (self.term.columns() as u16, self.term.screen_lines() as u16)
    }

    pub fn sync_deadline(&self) -> Option<std::time::Instant> {
        self.parser.sync_timeout().sync_timeout()
    }
    pub fn flush(&mut self) {
        self.parser.stop_sync(&mut self.term);
    }

    /// `taskTitle` of the desktop app: the name, else the label for an
    /// agent and the title for anything else.
    pub fn name(&self) -> String {
        let i = &self.info;
        let pick = |v: &Option<String>| v.as_deref().filter(|s| !s.is_empty()).map(str::to_owned);
        let label = (!i.label.is_empty()).then(|| i.label.clone());
        pick(&i.name)
            .or_else(|| {
                if i.role == Role::Agent {
                    label.clone().or(pick(&i.title))
                } else {
                    pick(&i.title).or(label.clone())
                }
            })
            .unwrap_or_else(|| crate::icons::agent_kind(i).to_owned())
    }

    pub fn feed(&mut self, data: &[u8], snapshot: Option<GridSize>) {
        feed(
            &mut self.term,
            &mut self.parser,
            self.requested,
            data,
            snapshot,
        );
    }

    /// The height of one line of the pane.
    pub fn line(&self) -> f32 {
        line_of(self.px)
    }

    pub fn hit(&self, pos: Point<Pixels>) -> (CellPoint, Side) {
        let width = self.cell;
        let p = pos - self.bounds.origin;
        let x = (p.x / width).clamp(0., self.term.columns() as f32 - 0.001);
        let y = ((p.y / px(self.line())) as usize).min(self.term.screen_lines() - 1);
        let side = if x.fract() < 0.5 {
            Side::Left
        } else {
            Side::Right
        };
        (
            viewport_to_point(
                self.term.grid().display_offset(),
                CellPoint::new(y, Column(x as usize)),
            ),
            side,
        )
    }

    pub fn paint(
        &mut self,
        active: bool,
        font: &Font,
        colors: &TermColors,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (width, text_px) = (self.cell, self.px);
        let found = self.found_on_screen();
        let mut found_at = 0;
        let content = self.term.renderable_content();
        let height = px(line_of(text_px));
        // `minimumContrastRatio` of themes.ts: 7 on a light terminal, 4.5 on the glass.
        let min = if crate::theme::is_light(colors.bg) {
            7.
        } else if self.glass.is_some() {
            crate::theme::GLASS_CONTRAST
        } else {
            1.
        };
        for item in content.display_iter {
            let flags = item.flags;
            if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            let y = item.point.line.0 + content.display_offset as i32;
            let origin =
                self.bounds.origin + point(width * item.point.column.0 as f32, height * y as f32);
            let w = if flags.contains(Flags::WIDE_CHAR) {
                width * 2.
            } else {
                width
            };
            let rect = Bounds::new(origin, size(w, height));
            let mut fg = color(item.fg, content.colors, colors);
            let mut bg = color(item.bg, content.colors, colors);
            let dim = flags.contains(Flags::DIM);
            if dim && min <= 1. {
                fg = crate::theme::mix(fg, colors.bg, 0.35);
            }
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg)
            }
            // The found text of this cell, and whether it is the selected match.
            while found.get(found_at).is_some_and(|m| m.1 < item.point) {
                found_at += 1;
            }
            let mark = found
                .get(found_at)
                .filter(|m| m.0 <= item.point)
                .map(|m| (m.2, fg, bg));
            if content
                .selection
                .as_ref()
                .is_some_and(|s| s.contains(item.point))
            {
                bg = colors.selection;
                fg = colors.selection_fg.unwrap_or(fg);
            }
            // A match shows over the selection that marks it.
            if let Some((selected, ink, ground)) = mark {
                fg = ink;
                bg = crate::theme::mix(ground, FOUND, if selected { 0.4 } else { 0.2 });
            }
            let cursor = active && item.point == content.cursor.point;
            if cursor {
                self.caret = rect;
                if matches!(
                    content.cursor.shape,
                    CursorShape::Block | CursorShape::HollowBlock
                ) {
                    bg = colors.cursor;
                    fg = colors.cursor_fg;
                }
            }
            // The least contrast, on the cell's own ground. The block cursor keeps its two colors.
            if min > 1. && !(bg == colors.cursor && fg == colors.cursor_fg) {
                // A cell with a ground of its own is not glass.
                let clear = self.glass.filter(|_| bg == colors.bg);
                fg = crate::theme::cell_ink(fg, clear.unwrap_or(bg), min, dim, clear.is_some());
            }
            if bg != colors.bg {
                window.paint_quad(fill(rect, rgb(bg)))
            }
            // A pane without the keys: the cursor is a hollow block, as xterm draws it.
            if !active
                && item.point == content.cursor.point
                && content.cursor.shape != CursorShape::Hidden
            {
                let c = rgb(colors.cursor);
                let (o, sz, one) = (rect.origin, rect.size, px(1.));
                for b in [
                    Bounds::new(o, size(sz.width, one)),
                    Bounds::new(o + point(px(0.), sz.height - one), size(sz.width, one)),
                    Bounds::new(o, size(one, sz.height)),
                    Bounds::new(o + point(sz.width - one, px(0.)), size(one, sz.height)),
                ] {
                    window.paint_quad(fill(b, c));
                }
            }
            if cursor && content.cursor.shape == CursorShape::Beam {
                window.paint_quad(fill(
                    Bounds::new(origin, size(px(2.), height)),
                    rgb(colors.cursor),
                ));
            }
            if flags.intersects(Flags::ALL_UNDERLINES)
                || (cursor && content.cursor.shape == CursorShape::Underline)
            {
                window.paint_quad(fill(
                    Bounds::new(origin + point(px(0.), height - px(2.)), size(w, px(1.))),
                    rgb(fg),
                ));
            }
            if item.c == ' ' || flags.contains(Flags::HIDDEN) {
                continue;
            }
            let mut text = item.c.to_string();
            if let Some(extra) = item.zerowidth() {
                text.extend(extra)
            }
            let mut face = font.clone();
            if flags.contains(Flags::BOLD) {
                face = face.bold()
            }
            if flags.contains(Flags::ITALIC) {
                face = face.italic()
            }
            let run = TextRun {
                len: text.len(),
                font: face,
                color: rgb(fg).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = window
                .text_system()
                .shape_line(text.into(), px(text_px), &[run], None);
            let _ = line.paint(origin, height, gpui::TextAlign::Left, None, window, cx);
        }
    }
}

/// The color of found text, as `terminalSearch.ts` sets it: 20% over the
/// ground of a match, 40% for the selected match.
const FOUND: u32 = 0xffb454;

/// A match: its first and last cell.
type Match = (CellPoint, CellPoint);

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

impl Screen {
    /// The matches of `query` in the lines `from` to `to`, in order. Case
    /// does not count. A line that wraps is one line with the lines it runs into.
    fn matches(&self, query: &[char], from: i32, to: i32) -> Vec<Match> {
        let g = self.term.grid();
        let (top, bottom, cols) = (g.topmost_line().0, g.bottommost_line().0, g.columns());
        let mut out = Vec::new();
        if query.is_empty() || cols == 0 {
            return out;
        }
        let wraps = |l: i32| g[Line(l)][Column(cols - 1)].flags.contains(Flags::WRAPLINE);
        let (mut l, to) = (from.max(top), to.min(bottom));
        while l > top && wraps(l - 1) {
            l -= 1;
        }
        let mut text: Vec<(char, CellPoint)> = Vec::new();
        while l <= bottom {
            for c in 0..cols {
                let cell = &g[Line(l)][Column(c)];
                if !cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    text.push((lower(cell.c), CellPoint::new(Line(l), Column(c))));
                }
            }
            if !wraps(l) || l == bottom {
                // The empty cells after the text are not text.
                while text.last().is_some_and(|(c, _)| *c == ' ') {
                    text.pop();
                }
                let mut i = 0;
                while i + query.len() <= text.len() {
                    let hit = text[i..i + query.len()]
                        .iter()
                        .zip(query)
                        .all(|((c, _), q)| c == q);
                    if hit {
                        out.push((text[i].1, text[i + query.len() - 1].1));
                        i += query.len();
                    } else {
                        i += 1;
                    }
                }
                text.clear();
                if l >= to {
                    break;
                }
            }
            l += 1;
        }
        out
    }

    /// The matches on screen, each with whether it is the selected one.
    fn found_on_screen(&self) -> Vec<(CellPoint, CellPoint, bool)> {
        if self.found.is_empty() {
            return Vec::new();
        }
        let top = -(self.term.grid().display_offset() as i32);
        let selected = self
            .term
            .selection
            .as_ref()
            .and_then(|s| s.to_range(&self.term));
        self.matches(&self.found, top, top + self.term.screen_lines() as i32 - 1)
            .into_iter()
            .map(|(a, b)| {
                let on = selected.as_ref().is_some_and(|r| r.start == a && r.end == b);
                (a, b, on)
            })
            .collect()
    }

    /// Find `query` in every line the terminal holds, scrollback too, as the
    /// search of xterm does: the next match after the selection, or the one
    /// before it, and from the other end after the last one. With no
    /// selection, the first match or the last. The match is selected, and a
    /// match out of sight comes to the middle of the pane. No match: no
    /// selection. True: there is a match.
    pub fn search(&mut self, query: &str, back: bool) -> bool {
        self.found = query.chars().map(lower).collect();
        let g = self.term.grid();
        let all = self.matches(&self.found, g.topmost_line().0, g.bottommost_line().0);
        let from = self
            .term
            .selection
            .as_ref()
            .and_then(|s| s.to_range(&self.term));
        let pick = match (&from, back) {
            (Some(r), false) => all.iter().find(|m| m.0 > r.end).or(all.first()),
            (Some(r), true) => all.iter().rev().find(|m| m.1 < r.start).or(all.last()),
            (None, false) => all.first(),
            (None, true) => all.last(),
        };
        let Some(&(start, end)) = pick else {
            self.term.selection = None;
            return false;
        };
        let mut selection = Selection::new(SelectionType::Simple, start, Side::Left);
        selection.update(end, Side::Right);
        self.term.selection = Some(selection);
        let rows = self.term.screen_lines() as i32;
        let offset = self.term.grid().display_offset() as i32;
        if !(0..rows).contains(&(start.line.0 + offset)) {
            self.term
                .scroll_display(Scroll::Delta(rows / 2 - start.line.0 - offset));
        }
        true
    }
}

fn color(c: Color, overrides: &Colors, theme: &TermColors) -> u32 {
    let pack = |Rgb { r, g, b }| u32::from_be_bytes([0, r, g, b]);
    let index = match c {
        Color::Spec(c) => return pack(c),
        Color::Indexed(i) => i as usize,
        Color::Named(n) => n as usize,
    };
    if let Some(c) = overrides[index] {
        return pack(c);
    }
    let ansi = &theme.ansi;
    match index {
        0..16 => ansi[index],
        16..232 => {
            let n = index - 16;
            let component = |v: usize| [0u32, 95, 135, 175, 215, 255][v % 6];
            component(n / 36) << 16 | component(n / 6) << 8 | component(n)
        }
        232..256 => (8 + 10 * (index as u32 - 232)) * 0x010101,
        256 => theme.fg,
        257 => theme.bg,
        258 => theme.cursor,
        // Dim colors.
        259..267 => crate::theme::mix(ansi[index - 259], theme.bg, 0.35),
        _ => theme.fg,
    }
}

/// Bytes from the daemon go into the grid. A snapshot starts a new grid of
/// its size, then the grid takes the size the pane asked for.
fn feed(
    term: &mut Term<VoidListener>,
    parser: &mut Processor,
    requested: Option<GridSize>,
    data: &[u8],
    snapshot: Option<GridSize>,
) {
    if let Some(size) = snapshot {
        // A session that has no size yet reports 0 by 0. A grid with no line
        // has no damage line either, and the next byte would index it.
        let size = size.usable();
        *parser = Processor::new();
        *term = Term::new(Default::default(), &size, VoidListener);
    }
    parser.advance(term, data);
    if snapshot.is_some()
        && let Some(size) = requested
    {
        term.resize(size.usable());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A snapshot of a session with no size, then synchronized output, as a
    /// starting agent sends it: the grid keeps one line, and nothing panics.
    #[test]
    fn a_snapshot_with_no_size_takes_output() {
        let mut term = Term::new(Default::default(), &GridSize(80, 24), VoidListener);
        let mut parser = Processor::new();
        feed(&mut term, &mut parser, None, b"", Some(GridSize(0, 0)));
        assert_eq!((term.columns(), term.screen_lines()), (2, 1));
        feed(
            &mut term,
            &mut parser,
            None,
            b"\x1b[?2026h\x1b[H\rhi\r\n\x1b[?2026l",
            None,
        );
        // The pane asked for a size: a new snapshot with no size, held in a
        // synchronized update, then more output and the end of the update.
        let asked = Some(GridSize(80, 24));
        feed(
            &mut term,
            &mut parser,
            asked,
            b"\x1b[?2026h\x1b[5;5H",
            Some(GridSize(0, 0)),
        );
        assert_eq!((term.columns(), term.screen_lines()), (80, 24));
        feed(&mut term, &mut parser, asked, b"\rok\x1b[?2026l", None);
        parser.stop_sync(&mut term);
    }
}
