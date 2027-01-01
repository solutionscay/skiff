use gpui::{App, Bounds, Font, Pixels, Task, Window, fill, point, px, rgba, size};
use skiff_core::session::Role;
use std::time::{Duration, Instant};

use super::{FONT_SIZE, GridSize, Screen};

const SCROLLBAR: f32 = 14.;
const READ_COLS: u16 = 120;

impl Screen {
    /// terminalFit.ts measures W and snaps the advance before fitting the PTY.
    /// WebKitGTK returns whole CSS pixels for the advance and each vertical
    /// metric. xterm applies lineHeight to the device-pixel character box.
    pub(crate) fn measure(
        &mut self,
        area: Bounds<Pixels>,
        font: &Font,
        text: f32,
        app_size: f32,
        window: &Window,
    ) -> GridSize {
        let (width, height, scale) = cell(font, text, window);
        self.px = text;
        self.cell = px(width / scale);
        self.line_height = height / scale;

        // CSS padding follows app zoom even when only this pane changes font.
        let inset = 16. * app_size / FONT_SIZE;
        let GridSize(cols, rows) = fit(area, width, height, scale, inset);
        let (cols, left) = if self.info.role == Role::Agent && cols > READ_COLS {
            (
                READ_COLS,
                ((f32::from(area.size.width) - f32::from(self.cell) * f32::from(READ_COLS)) / 2.)
                    .floor(),
            )
        } else {
            (cols, inset)
        };
        self.bounds = Bounds::new(
            area.origin + point(px(left), px(0.)),
            size(
                self.cell * f32::from(cols),
                px(self.line_height * f32::from(rows)),
            ),
        );
        self.scrollbar.area = area;
        self.scrollbar.track = Bounds::new(
            point(area.right() - px(SCROLLBAR), area.origin.y),
            size(px(SCROLLBAR), self.bounds.size.height.round()),
        );
        GridSize(cols, rows)
    }
}

/// The device-pixel advance and line height of a cell, and the scale.
fn cell(font: &Font, text: f32, window: &Window) -> (f32, f32, f32) {
    let fonts = window.text_system();
    let id = fonts.resolve_font(font);
    let scale = window.scale_factor();
    let advance = fonts
        .advance(id, px(text), 'W')
        .map_or(text * 0.6, |a| f32::from(a.width));
    let ascent = f32::from(fonts.ascent(id, px(text))).round();
    let descent = f32::from(fonts.descent(id, px(text))).abs().round();
    let width = (advance.round() * scale).floor().max(1.);
    let height = (((ascent + descent) * scale).ceil() * 1.3).floor().max(1.);
    (width, height, scale)
}

/// The columns and rows that fit `area`, inside its padding and scrollbar.
fn fit(area: Bounds<Pixels>, width: f32, height: f32, scale: f32, inset: f32) -> GridSize {
    let right = inset.max(SCROLLBAR).floor();
    let room = f32::from(area.size.width).floor() - inset.floor() - right;
    let cols = ((room * scale / width) as u16).max(2);
    let rows = ((f32::from(area.size.height).floor() * scale / height) as u16).max(1);
    GridSize(cols, rows)
}

/// The grid a terminal of no agent would take in `area`: what `measure`
/// gives before it draws.
pub(crate) fn grid_in(
    area: Bounds<Pixels>,
    font: &Font,
    text: f32,
    app_size: f32,
    window: &Window,
) -> GridSize {
    let (width, height, scale) = cell(font, text, window);
    fit(area, width, height, scale, 16. * app_size / FONT_SIZE)
}

#[derive(Default)]
pub(super) struct Scrollbar {
    area: Bounds<Pixels>,
    track: Bounds<Pixels>,
    last: (usize, usize),
    hide: Option<(Instant, Task<()>)>,
}

impl Scrollbar {
    /// The xterm slider shows on hover and for 500ms after scrolling.
    pub(super) fn paint(
        &mut self,
        history: usize,
        offset: usize,
        line: f32,
        fg: u32,
        window: &mut Window,
        cx: &App,
    ) {
        let moved = self.last != (history, offset);
        self.last = (history, offset);
        let hovered = window.is_window_hovered() && self.area.contains(&window.mouse_position());
        if hovered || history == 0 {
            self.hide = None;
        } else if moved {
            let hold = Duration::from_millis(500);
            let until = Instant::now() + hold;
            let wake = window.spawn(cx, async move |cx| {
                cx.background_executor().timer(hold).await;
                cx.update(|window, _| window.refresh()).ok();
            });
            self.hide = Some((until, wake));
        }
        let recent = self
            .hide
            .as_ref()
            .is_some_and(|(until, _)| Instant::now() < *until);
        if history == 0 || !(hovered || recent) {
            return;
        }
        let track = self.track;
        let height = f32::from(track.size.height);
        let total = height + history as f32 * line;
        let thumb = (height * height / total).floor().max(20.).min(height);
        let top = (height - thumb) * history.saturating_sub(offset) as f32 / history as f32;
        let rect = Bounds::new(
            track.origin + point(px(0.), px(top.round())),
            size(track.size.width, px(thumb)),
        );
        let opacity = if rect.contains(&window.mouse_position()) {
            0x66
        } else {
            0x33
        };
        window.paint_quad(fill(rect, rgba(fg << 8 | opacity)));
    }
}
