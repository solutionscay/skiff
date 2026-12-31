use alacritty_terminal::{
    grid::{Dimensions, Scroll},
    term::TermMode,
};
use gpui::{Modifiers, Pixels, Point, ScrollEvent, TouchPhase, px};

use super::Screen;

#[derive(Default)]
pub(super) struct Wheel {
    pixels: f32,
    local: bool,
}

impl Wheel {
    fn lines(&mut self, event: &ScrollEvent, height: f32, local: bool) -> i32 {
        let delta = event.delta.pixel_delta(px(height));
        // GPUI on X11 maps Shift-wheel to the horizontal axis.
        let dy = if event.modifiers.shift && delta.y == px(0.) {
            delta.x
        } else {
            delta.y
        } / px(1.);
        if self.local != local
            || matches!(
                event.touch_phase,
                TouchPhase::Started | TouchPhase::Cancelled
            )
            || self.pixels * dy < 0.
        {
            self.pixels = 0.;
        }
        self.local = local;
        if !dy.is_finite() || event.touch_phase == TouchPhase::Cancelled {
            return 0;
        }
        self.pixels += dy;
        let lines = (self.pixels / height) as i32;
        self.pixels %= height;
        lines
    }
}

impl Screen {
    /// Local history moves by rows. Like xterm, send one report or cursor
    /// key per wheel event once the accumulated motion reaches a row.
    pub fn scroll(&mut self, event: &ScrollEvent, selecting: bool) -> Option<Vec<u8>> {
        let mode = *self.term.mode();
        let mouse = self.protocol.mouse >= 1000;
        // On an idle Skipper, a synthesized Up could put history into
        // the line that receives notices. Keep the wheel local in that
        // case. Mouse tracking and actual cursor keys are independent.
        let recipient = self.info.coordinator || self.info.skipper.is_some();
        let arrows = mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL)
            && !(recipient && self.info.state == skiff_core::session::SessionState::Idle);
        let local = self.exited || selecting || event.modifiers.shift || !(mouse || arrows);
        let lines = self.pane_wheel.lines(event, self.line(), local);
        if lines == 0 {
            return None;
        }
        if local {
            // The fixed grid can be taller than the pane. Scroll the
            // clipped rows too, without resizing another window's PTY.
            let grid = self.term.grid();
            let offset = grid.display_offset() as i32;
            let target = (offset + self.extra_back as i32)
                .saturating_add(lines)
                .max(0);
            self.extra_back = if self.fit.is_some() && !self.fixed() {
                (target as usize).saturating_sub(grid.history_size())
            } else {
                0
            };
            let delta = target - offset;
            self.term.scroll_display(Scroll::Delta(delta));
            return None;
        }
        let up = lines > 0;
        if !mouse {
            let prefix = if mode.contains(TermMode::APP_CURSOR) {
                b'O'
            } else {
                b'['
            };
            return Some(vec![0x1b, prefix, if up { b'A' } else { b'B' }]);
        }

        self.mouse(
            event.position,
            event.modifiers,
            if up { 64 } else { 65 },
            false,
        )
    }

    pub fn tracking(&self) -> bool {
        !self.exited && self.protocol.mouse != 0
    }

    /// Button codes 32..35 are motion. Suppress repeated moves within a cell.
    pub fn mouse(
        &mut self,
        position: Point<Pixels>,
        mods: Modifiers,
        code: u8,
        release: bool,
    ) -> Option<Vec<u8>> {
        let mode = self.protocol.mouse;
        if !self.tracking() || (mode == 9 && (release || code >= 32)) {
            return None;
        }
        let motion = (32..=35).contains(&code);
        if motion && !(mode == 1003 || (mode == 1002 && code != 35)) {
            return None;
        }
        // Reports use viewport coordinates, even over blank cells or history.
        let p = position - self.bounds.origin;
        let col = ((p.x / self.cell) as usize + self.origin.0).min(self.term.columns() - 1) + 1;
        let row = ((p.y / px(self.line())) as usize + self.origin.1)
            .min(self.term.screen_lines() - 1)
            + 1;
        let (col, row) = if self.protocol.encoding == 1016 {
            let w = f32::from(self.cell);
            let h = self.line();
            let pixel = |p: gpui::Pixels, offset: usize, unit: f32, limit: usize| {
                (f32::from(p).max(0.) + offset as f32 * unit).min(limit as f32 * unit - 1.) as usize
            };
            (
                pixel(p.x, self.origin.0, w, self.term.columns()),
                pixel(p.y, self.origin.1, h, self.term.screen_lines()),
            )
        } else {
            (col, row)
        };
        let mut button = code;
        if mode != 9 {
            button |= (u8::from(mods.shift) << 2)
                | (u8::from(mods.alt) << 3)
                | (u8::from(mods.control) << 4);
        }
        let cell = (button, col, row);
        if motion && self.last_motion == Some(cell) {
            return None;
        }
        self.last_motion = motion.then_some(cell);
        if self.protocol.encoding != 0 {
            let end = if release { 'm' } else { 'M' };
            return Some(format!("\x1b[<{button};{col};{row}{end}").into_bytes());
        }
        if release {
            button |= 3;
        }
        let mut bytes = vec![0x1b, b'[', b'M', button + 32];
        for value in [col + 32, row + 32] {
            bytes.push(u8::try_from(value).ok()?);
        }
        Some(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::Wheel;
    use gpui::{Modifiers, Pixels, Point, ScrollDelta, ScrollEvent, point, px};

    #[test]
    fn trackpad_motion_accumulates_per_pane_and_input_target() {
        let mut wheel = Wheel::default();
        let pixels = |y| ScrollEvent {
            delta: ScrollDelta::Pixels(point(px(0.), px(y))),
            ..Default::default()
        };
        for _ in 0..16 {
            assert_eq!(wheel.lines(&pixels(1.), 17., true), 0);
        }
        assert_eq!(wheel.lines(&pixels(1.), 17., true), 1);
        assert_eq!(wheel.lines(&pixels(-16.), 17., true), 0);
        assert_eq!(wheel.lines(&pixels(-1.), 17., false), 0);
        assert_eq!(wheel.lines(&pixels(-16.), 17., false), -1);
        let half = ScrollEvent {
            delta: ScrollDelta::Lines(point(0., 0.5)),
            ..Default::default()
        };
        assert_eq!(wheel.lines(&half, 17., true), 0);
        assert_eq!(wheel.lines(&half, 17., true), 1);
    }
}
