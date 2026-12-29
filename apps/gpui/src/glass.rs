//! Glass, as `appearance/glass.ts` and `appearance/glassGround.ts` do it
//! where the system gives no blur: one still picture under the whole app, a
//! soft light and dark in the theme's own hue, and surfaces that let some of
//! it through. Terminals are the clearest. The bars, the lists and Settings
//! are more solid. Menus and dialogs stay solid.
use gpui::{
    AnyElement, Hsla, Image, ImageFormat, IntoElement, ObjectFit, Styled, StyledImage, img, rgb,
};

use crate::{Workspace, theme, tree::rgba_of};

/// How much of the ground a terminal and a panel show at 100.
const PANE_CLEAR: f32 = 0.4;
const PANEL_CLEAR: f32 = 0.267;
/// The points of the picture. The blur between them makes it smooth.
const NX: usize = 32;
const NY: usize = 20;
/// The darkest and the lightest gray of the ground, for a dark and a light app.
const DARK: (f32, f32) = (12., 98.);
const LIGHT: (f32, f32) = (158., 255.);

/// `softLight`: light from the top left, a weaker one at the foot right, dark between them.
fn soft_light(x: f32, y: f32) -> f32 {
    let spot = |cx: f32, cy: f32, rx: f32, ry: f32| {
        (-((x - cx) / rx).powi(2) - ((y - cy) / ry).powi(2)).exp()
    };
    (0.1 + 0.85 * spot(0.28, 0.02, 0.42, 0.62)
        + 0.7 * spot(0.86, 1.02, 0.4, 0.58)
        + 0.22 * spot(0.62, 0.42, 0.3, 0.35))
    .min(1.)
}

/// The ground as an SVG: one square for each point, blurred into one surface.
fn ground_svg(main: u32, light: bool) -> String {
    let c = [
        (main >> 16 & 255) as f32 / 255.,
        (main >> 8 & 255) as f32 / 255.,
        (main & 255) as f32 / 255.,
    ];
    // The theme's hue, half gray, so the ground stays quiet. The brightest channel is 1.
    let l = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let calm = c.map(|x| x * 0.5 + l * 0.5);
    let top = calm.iter().cloned().fold(0.01, f32::max);
    let hue = calm.map(|x| x / top);
    let (lo, hi) = if light { LIGHT } else { DARK };
    let mut out = String::from(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 20" width="560" height="350" preserveAspectRatio="none"><defs><filter id="b" filterUnits="userSpaceOnUse" x="-4" y="-4" width="40" height="28"><feGaussianBlur stdDeviation="0.9"/></filter></defs><g filter="url(#b)">"#,
    );
    for j in -3..NY as i32 + 3 {
        for i in -3..NX as i32 + 3 {
            let x = i.clamp(0, NX as i32 - 1) as f32 / (NX - 1) as f32;
            let y = j.clamp(0, NY as i32 - 1) as f32 / (NY - 1) as f32;
            let step = lo + (hi - lo) * soft_light(x, y);
            let px = hue.map(|h| {
                // On a dark ground the hue takes light away; on a light one it stains the white a little.
                let base = if light {
                    step - (1. - h) * 46.
                } else {
                    step * h
                };
                base.clamp(lo * if light { 1. } else { 0.4 }, hi).round() as u32
            });
            // GPUI reads an SVG picture's red and blue the other way round.
            out.push_str(&format!(
                r##"<rect x="{i}" y="{j}" width="1.05" height="1.05" fill="#{:02x}{:02x}{:02x}"/>"##,
                px[2], px[1], px[0]
            ));
        }
    }
    out.push_str("</g></svg>");
    out
}

impl Workspace {
    /// The level of the glass, 0 (off) to 100.
    pub fn glass_level(&self) -> u8 {
        self.glass_set.unwrap_or(0).min(100)
    }

    /// A bar, a list or a page on the glass: `PANEL_CLEAR` of the ground shows at 100.
    pub fn panel(&self, color: u32) -> Hsla {
        match self.glass_level() {
            0 => rgb(color).into(),
            level => rgba_of(color, 1. - PANEL_CLEAR * f32::from(level) / 100.),
        }
    }

    /// The shown project's background image and how opaque its panes are
    /// over it, in percent. The opacity dialog's value shows while it is open.
    pub fn backdrop(&self) -> Option<(std::path::PathBuf, u8)> {
        let p = self.current_project().and_then(|i| self.projects.get(i))?;
        let file = std::path::PathBuf::from(p.background.as_ref()?);
        let trial = self
            .opacity
            .as_ref()
            .filter(|(name, _)| *name == p.name)
            .map(|(_, percent)| *percent);
        Some((
            file,
            trial
                .or(p.background_opacity)
                .unwrap_or(crate::prompt::OPACITY_DEFAULT),
        ))
    }

    /// A terminal's ground on the glass: the clearest surface.
    pub fn pane_fill(&self, color: u32) -> Hsla {
        // Over the project's image, the panes are as opaque as the project says.
        if let Some((_, percent)) = self.backdrop() {
            return rgba_of(color, f32::from(percent) / 100.);
        }
        match self.glass_level() {
            0 => rgb(color).into(),
            level => rgba_of(color, 1. - PANE_CLEAR * f32::from(level) / 100.),
        }
    }

    /// The picture under the whole app while the glass is on.
    pub fn ground_el(&self) -> Option<AnyElement> {
        if self.glass_level() == 0 {
            return None;
        }
        let main = theme::hex(&self.app_signature).unwrap_or(0x8aa0b8);
        let key = format!("{main:06x} {}", self.tokens.light);
        let mut kept = self.ground.borrow_mut();
        if kept.as_ref().is_none_or(|k| k.0 != key) {
            let svg = ground_svg(main, self.tokens.light);
            *kept = Some((
                key,
                std::sync::Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes())),
            ));
        }
        let image = kept.as_ref()?.1.clone();
        Some(
            img(image)
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(ObjectFit::Fill)
                .into_any_element(),
        )
    }
}
