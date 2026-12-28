use alacritty_terminal::{
    Term,
    event::VoidListener,
    grid::Dimensions,
    index::{Column, Point as CellPoint, Side},
    term::{cell::Flags, color::Colors, viewport_to_point},
    vte::ansi::{Color, CursorShape, Processor, Rgb},
};
use gpui::{App, Bounds, Font, Pixels, Point, TextRun, Window, fill, point, px, rgb, size};
use skiff_core::session::SessionInfo;

pub const BG: u32 = 0x0f1216;
pub const TEXT: u32 = 0xe6e8eb;
pub const HEIGHT: f32 = 20.;
pub const FONT_SIZE: f32 = 14.;

#[derive(Clone, Copy, PartialEq)]
pub struct GridSize(pub u16, pub u16);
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
    pub timer: Option<std::time::Instant>,
}

impl Screen {
    pub fn new(info: SessionInfo) -> Self {
        let size = GridSize(info.cols.max(2), info.rows.max(1));
        Self {
            info,
            term: Term::new(Default::default(), &size, VoidListener),
            parser: Processor::new(),
            bounds: Default::default(),
            caret: Default::default(),
            requested: None,
            exited: false,
            wheel: 0.,
            timer: None,
        }
    }

    pub fn sync_deadline(&self) -> Option<std::time::Instant> {
        self.parser.sync_timeout().sync_timeout()
    }
    pub fn flush(&mut self) {
        self.parser.stop_sync(&mut self.term);
    }

    pub fn name(&self, index: usize) -> String {
        let name = self
            .info
            .name
            .as_ref()
            .or(self.info.title.as_ref())
            .cloned()
            .unwrap_or_else(|| format!("{} {}", self.info.label, index + 1));
        if self.exited {
            format!("{name} · Exited")
        } else {
            name
        }
    }

    pub fn feed(&mut self, data: &[u8], snapshot: Option<GridSize>) {
        if let Some(size) = snapshot {
            self.parser = Processor::new();
            self.term = Term::new(Default::default(), &size, VoidListener);
        }
        self.parser.advance(&mut self.term, data);
        if snapshot.is_some()
            && let Some(size) = self.requested
        {
            self.term.resize(size);
        }
    }

    pub fn hit(&self, pos: Point<Pixels>, width: Pixels) -> (CellPoint, Side) {
        let p = pos - self.bounds.origin;
        let x = (p.x / width).clamp(0., self.term.columns() as f32 - 0.001);
        let y = ((p.y / px(HEIGHT)) as usize).min(self.term.screen_lines() - 1);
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
        width: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) {
        let content = self.term.renderable_content();
        let height = px(HEIGHT);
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
            let mut fg = color(item.fg, content.colors);
            let mut bg = color(item.bg, content.colors);
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg)
            }
            if content
                .selection
                .as_ref()
                .is_some_and(|s| s.contains(item.point))
            {
                bg = 0x40506b;
                fg = TEXT;
            }
            let cursor = active && item.point == content.cursor.point;
            if cursor {
                self.caret = rect;
                if matches!(
                    content.cursor.shape,
                    CursorShape::Block | CursorShape::HollowBlock
                ) {
                    bg = TEXT;
                    fg = BG;
                }
            }
            if bg != BG {
                window.paint_quad(fill(rect, rgb(bg)))
            }
            if cursor && content.cursor.shape == CursorShape::Beam {
                window.paint_quad(fill(Bounds::new(origin, size(px(2.), height)), rgb(TEXT)));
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
                .shape_line(text.into(), px(FONT_SIZE), &[run], None);
            let _ = line.paint(origin, height, window, cx);
        }
    }
}

fn color(c: Color, overrides: &Colors) -> u32 {
    let pack = |Rgb { r, g, b }| u32::from_be_bytes([0, r, g, b]);
    let index = match c {
        Color::Spec(c) => return pack(c),
        Color::Indexed(i) => i as usize,
        Color::Named(n) => n as usize,
    };
    if let Some(c) = overrides[index] {
        return pack(c);
    }
    const ANSI: [u32; 16] = [
        0x15191f, 0xf07178, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xc3c9d1, 0x7d8794,
        0xff8a80, 0x7fd08a, 0xffcf8a, 0x89baff, 0xd6afff, 0x7ee0cb, 0xffffff,
    ];
    match index {
        0..16 => ANSI[index],
        16..232 => {
            let n = index - 16;
            let component = |v: usize| [0u32, 95, 135, 175, 215, 255][v % 6];
            component(n / 36) << 16 | component(n / 6) << 8 | component(n)
        }
        232..256 => (8 + 10 * (index as u32 - 232)) * 0x010101,
        256 => TEXT,
        257 => BG,
        259..267 => ANSI[index - 259],
        _ => TEXT,
    }
}
