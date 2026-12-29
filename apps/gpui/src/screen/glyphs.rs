use gpui::{
    App, Bounds, ContentMask, Font, FontFallbacks, PathBuilder, Pixels, ShapedLine, TextAlign,
    Window, fill, point, px, rgb, size,
};

/// Try color emoji and regular CJK faces before the platform chooses a
/// substitute. Keep the terminal's own advance for every fallback glyph.
pub(super) fn face(base: &Font) -> Font {
    static FALLBACKS: std::sync::LazyLock<FontFallbacks> = std::sync::LazyLock::new(|| {
        FontFallbacks::from_fonts(
            [
                "Noto Color Emoji",
                "Apple Color Emoji",
                "Segoe UI Emoji",
                "Noto Sans Mono CJK JP",
                "Droid Sans Fallback",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
        )
    });
    let mut face = base.clone();
    face.fallbacks = Some(FALLBACKS.clone());
    face
}

/// WebKit synthesizes oblique when the bundled family has only upright
/// faces. GPUI can resolve italic to the same upright face. In that case
/// shift horizontal bands of the same cached glyph around its baseline.
pub(super) fn oblique(line: &ShapedLine, rect: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let scale = window.scale_factor();
    let height = rect.size.height;
    let baseline = f32::from((height + line.ascent - line.descent) / 2.) * scale;
    let rows = (f32::from(height) * scale).round() as i32;
    let shift = |y: i32| ((baseline - y as f32) * 0.25).round();
    let mut start = 0;
    for end in 1..=rows {
        if end != rows && shift(end) == shift(start) {
            continue;
        }
        let origin = rect.origin + point(px(shift(start) / scale), px(0.));
        let bounds = Bounds::new(
            origin + point(-rect.size.width, px(start as f32 / scale)),
            size(rect.size.width * 3., px((end - start) as f32 / scale)),
        );
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            let _ = line.paint(origin, height, TextAlign::Left, None, window, cx);
        });
        start = end;
    }
}

/// xterm draws rules against the cell edges, including the leading
/// above and below the font. A font glyph alone leaves gaps at 1.3.
pub(super) fn draw(c: char, cell: Bounds<Pixels>, ink: u32, window: &mut Window) -> bool {
    let (w, h) = (f32::from(cell.size.width), f32::from(cell.size.height));
    let scale = window.scale_factor();
    let snap = |v: f32| (v * scale).floor() / scale;
    let (x, y) = (snap(w / 2.), snap(h / 2.));
    let at = |a, b| cell.origin + point(px(a), px(b));
    let color = rgb(ink);
    if matches!(c, '╭' | '╮' | '╯' | '╰') {
        let down = matches!(c, '╭' | '╮');
        let right = matches!(c, '╭' | '╰');
        let mut path = PathBuilder::stroke(px(1.));
        let middle = at(x + 0.5, y + 0.5);
        let bend = at(x + 0.5, y + 0.5 + if down { w / 2. } else { -w / 2. });
        path.move_to(at(x + 0.5, if down { h } else { 0. }));
        path.line_to(bend);
        path.cubic_bezier_to(at(if right { w } else { 0. }, y + 0.5), bend, middle);
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
        return true;
    }
    let mut bar = |left, top, right: f32, bottom: f32| {
        window.paint_quad(fill(
            Bounds::new(at(left, top), size(px(right - left), px(bottom - top))),
            color,
        ));
    };
    match c {
        '▀' => bar(0., 0., w, y),
        '▁'..='█' => bar(0., h * ('█' as u32 - c as u32) as f32 / 8., w, h),
        '▉'..='▏' => bar(0., 0., w * ('▐' as u32 - c as u32) as f32 / 8., h),
        '▐' => bar(x, 0., w, h),
        '░' | '▒' | '▓' => {
            let step = if c == '░' { 4 } else { 2 };
            let (cols, rows) = ((w * scale).round() as i32, (h * scale).round() as i32);
            let unit = |v: i32| v as f32 / scale;
            for row in 0..rows {
                let top = unit(row);
                let bottom = unit(row + 1);
                if row % 2 == 1 {
                    if c == '▓' {
                        bar(0., top, w, bottom);
                    }
                    continue;
                }
                let first = if c == '░' {
                    row % 4
                } else {
                    (row / 2 + i32::from(c == '▓')) % 2
                };
                for col in (first..cols).step_by(step) {
                    bar(unit(col), top, unit(col + 1), bottom);
                }
            }
        }
        '═' | '║' | '╔' | '╗' | '╚' | '╝' => {
            let right = matches!(c, '╔' | '╚');
            let down = matches!(c, '╔' | '╗');
            for offset in [-0.15 * w, 0.15 * w] {
                let a = snap(w / 2. + offset);
                let b = snap(h / 2. + if right == down { offset } else { -offset });
                match c {
                    '═' => bar(0., b, w, b + 1.),
                    '║' => bar(a, 0., a + 1., h),
                    _ => {
                        bar(
                            if right { a } else { 0. },
                            b,
                            if right { w } else { a + 1. },
                            b + 1.,
                        );
                        bar(
                            a,
                            if down { b } else { 0. },
                            a + 1.,
                            if down { h } else { b + 1. },
                        );
                    }
                }
            }
        }
        _ => {
            let left = "─┐┘┤┬┴┼━┓┛┫┳┻╋╴╸".contains(c);
            let right = "─┌└├┬┴┼━┏┗┣┳┻╋╶╺".contains(c);
            let up = "│└┘├┤┴┼┃┗┛┣┫┻╋╵╹".contains(c);
            let down = "│┌┐├┤┬┼┃┏┓┣┫┳╋╷╻".contains(c);
            let d = if "━┃┏┓┗┛┣┫┳┻╋╸╹╺╻".contains(c) {
                1.
            } else {
                0.
            };
            if left || right {
                bar(
                    if left { 0. } else { x - d },
                    y - d,
                    if right { w } else { x + 1. + d },
                    y + 1. + d,
                );
            }
            if up || down {
                bar(
                    x - d,
                    if up { 0. } else { y - d },
                    x + 1. + d,
                    if down { h } else { y + 1. + d },
                );
            }
            return left || right || up || down;
        }
    }
    true
}
