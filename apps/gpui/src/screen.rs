use alacritty_terminal::{
    Term,
    event::VoidListener,
    grid::Dimensions,
    index::{Column, Point as CellPoint, Side},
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
        let content = self.term.renderable_content();
        let height = px(line_of(text_px));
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
            if flags.contains(Flags::DIM) {
                fg = crate::theme::mix(fg, colors.bg, 0.35);
            }
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg)
            }
            if content
                .selection
                .as_ref()
                .is_some_and(|s| s.contains(item.point))
            {
                bg = colors.selection;
                fg = colors.selection_fg.unwrap_or(fg);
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
