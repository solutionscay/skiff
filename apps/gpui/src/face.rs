//! A Skipper's face as a standalone SVG document, for resvg.
//!
//! Port of `apps/desktop/src/appearance/skipperAvatar.ts` and of the drawing
//! part of `apps/desktop/src/workspace/skipperFace.ts`. The face is at rest:
//! the eyes are open and the head is not turned.
//!
//! API:
//! - `Finish`, `Finish::parse`, `Finish::DEFAULT`, `Finish::as_str`
//! - `hash(text)`: the reference `hash`
//! - `avatar_color(name, stored, theme_color)`: the reference `avatarColor`
//! - `skipper_svg(name, seed, color, finish)`: a project or fleet Skipper
//! - `admiral_svg(seed, color, finish)`: the Admiral
//! - `Pose`, `skipper_svg_posed`, `admiral_svg_posed`: a face in a Mission
//!   control state, as `.mission-face` of `styles/skippers.css` draws it
//! - `Stance`, `skipper_svg_in`, `admiral_svg_in`: a face at one moment of its
//!   blink and its head turn
//! - `face_hash(name, seed)`: the hash that gives a face its shape and rhythm
//! - `motion`: the rhythm over time, the pictures and the wake timer
//! - `VIEW_SIDE`, `FACE_SIDE`, `VIEW_MARGIN`: the geometry of the document
//!
//! Each document has the viewBox `-16 -16 64 64`. The face is the 32-unit box
//! at 0,0. The 16-unit margin holds the fur and the shadows, as the
//! reference's image layers do. To show a face `s` pixels wide, draw the image
//! `s * VIEW_SIDE / FACE_SIDE` pixels wide and move it up and left by
//! `s * VIEW_MARGIN / FACE_SIDE`. The reference rasterizes at 4 pixels per
//! unit and scales down.
//!
//! Differences from the reference:
//! - The body shade is not a `mix-blend-mode` layer. The body has one color,
//!   so the blend is computed here for each gradient stop, in linear light as
//!   WebKitGTK blends it (`BLEND_LINEAR`).
//! - The filters, gradients and colors are inline in each document.
//!
//! Not ported: the 0.6 opacity of a finished ledger row.

use std::fmt::Write;

mod layers;
pub mod motion;

#[cfg(test)]
mod bake;

/// The side of the viewBox, in face units.
pub const VIEW_SIDE: f32 = 64.0;
/// The side of the face box, in face units.
pub const FACE_SIDE: f32 = 32.0;
/// The margin on each side of the face box, in face units.
pub const VIEW_MARGIN: f32 = 16.0;

/// The avatar finish: "flat", "gummy" or "plush".
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Finish {
    Flat,
    Gummy,
    Plush,
}

impl Finish {
    /// The finish when none is stored.
    pub const DEFAULT: Finish = Finish::Plush;

    /// A stored finish, else the default.
    pub fn parse(s: &str) -> Finish {
        match s {
            "flat" => Finish::Flat,
            "gummy" => Finish::Gummy,
            "plush" => Finish::Plush,
            _ => Finish::DEFAULT,
        }
    }

    /// The stored name of the finish.
    pub fn as_str(self) -> &'static str {
        match self {
            Finish::Flat => "flat",
            Finish::Gummy => "gummy",
            Finish::Plush => "plush",
        }
    }
}

/// The twelve avatar colors, around the hue circle.
pub const AVATAR_SWATCHES: [&str; 12] = [
    "#ff4f4f", "#ff8a3d", "#ffbf2e", "#a8d930", "#3fcf7a", "#24c9b4", "#3cb4f5", "#4f7fff",
    "#8466ff", "#b35cff", "#f25fd0", "#ff5f94",
];

/// The body color when the given color is not "#rrggbb": the stylesheet's `--project-default`.
const PROJECT_DEFAULT: [u8; 3] = [0xb6, 0x9c, 0xff];
const VISOR: &str = "#192230";

/// WebKitGTK computes `mix-blend-mode` in linear light. `false` blends the sRGB values.
const BLEND_LINEAR: bool = true;

/// FNV-1a over UTF-16 code units: the same name gives the same avatar on every machine.
pub fn hash(text: &str) -> u32 {
    text.encode_utf16().fold(0x811c_9dc5_u32, |h, unit| {
        (h ^ u32::from(unit)).wrapping_mul(0x0100_0193)
    })
}

/// "#rrggbb" as three channels, else `None`.
fn parse_hex(v: &str) -> Option<[u8; 3]> {
    let digits = v.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(digits, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// Hue in degrees and saturation, 0 to 1.
fn hue_sat(rgb: [u8; 3]) -> (f64, f64) {
    let [r, g, b] = rgb.map(|v| f64::from(v) / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let l = (max + min) / 2.0;
    if d == 0.0 {
        return (0.0, 0.0);
    }
    let hue = if max == r {
        ((g - b) / d + 6.0) % 6.0
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (hue * 60.0, d / (1.0 - (2.0 * l - 1.0).abs()))
}

/// The face's color. A stored color wins. Else the theme's color picks the
/// nearest swatch by hue, and the name picks that swatch or one of its two
/// neighbours. A grey theme color (saturation under 0.25) or none: the name
/// picks from all twelve.
pub fn avatar_color(name: &str, stored: Option<&str>, theme_color: Option<&str>) -> String {
    if let Some(own) = stored.and_then(parse_hex) {
        return hex(own);
    }
    let h = hash(name) as usize;
    let n = AVATAR_SWATCHES.len();
    let (hue, sat) = theme_color.and_then(parse_hex).map_or((0.0, 0.0), hue_sat);
    if sat < 0.25 {
        return AVATAR_SWATCHES[h % n].to_string();
    }
    let gap = |c: &str| {
        let d = (hue_sat(parse_hex(c).unwrap_or_default()).0 - hue).abs() % 360.0;
        d.min(360.0 - d)
    };
    let mut near = 0;
    for i in 1..n {
        if gap(AVATAR_SWATCHES[i]) < gap(AVATAR_SWATCHES[near]) {
            near = i;
        }
    }
    AVATAR_SWATCHES[(near + h % 3 + n - 1) % n].to_string()
}

/// A number as a JavaScript template string writes it.
fn num(v: f64) -> String {
    if v == 0.0 {
        "0".to_string()
    } else {
        format!("{v}")
    }
}

/// The body color: 85% of the face's color on black.
fn fill_of(color: &str) -> [u8; 3] {
    parse_hex(color)
        .unwrap_or(PROJECT_DEFAULT)
        .map(|v| (f64::from(v) * 0.85).round() as u8)
}

/// Bodies, each with the height of its eye line. A round 3-unit stroke softens every corner.
const BODIES: [(&str, f64); 8] = [
    (
        "M16 5c8.5 0 11 2.5 11 11s-2.5 11-11 11S5 24.5 5 16 7.5 5 16 5z",
        15.0,
    ), // squircle
    ("M5 26V16a11 11 0 0 1 22 0v10z", 17.0), // dome
    (
        "M5 22c0-8 2.5-14 6-14 2 0 3 2 5 2s3-2 5-2c3.5 0 6 6 6 14 0 3-1.5 5-4.5 5h-13C6.5 27 5 25 5 22z",
        18.0,
    ), // bun
    ("M16 5l10 6v10l-10 6-10-6V11z", 16.0),  // hex
    ("M4 16C8 8 24 8 28 16 24 24 8 24 4 16z", 15.0), // lemon
    (
        "M6 6h20v9c0 6.5-4.5 10.5-10 12.5C10.5 25.5 6 21.5 6 15z",
        13.0,
    ), // shield
    ("M5 7h22l-4.5 19h-13z", 13.0),          // keystone
    ("M9 7l10-2 8 7.5-1.5 10.5-10 4L5 21z", 15.0), // pebble
];

/// The eye styles: the width, the height and the middle of one eye, for its visor.
const EYES: [(f64, f64, f64); 6] = [
    (4.6, 4.6, 0.0), // dots
    (3.2, 6.4, 0.0), // tall
    (5.4, 7.1, 0.0), // set
    (5.4, 7.1, 0.0), // unsure
    (6.0, 2.6, 0.0), // calm
    (8.0, 4.4, 0.2), // glad
];

/// One eye at 0,0. `s` is +1 for the right eye and -1 for the left.
fn eye(style: usize, s: i32) -> String {
    const TALL: &str = r#"<rect x="-1.6" y="-3.2" width="3.2" height="6.4" rx="1.6""#;
    match style {
        0 => r#"<circle r="2.3"/>"#.to_string(),
        1 => format!("{TALL}/>"),
        2 => format!(r#"{TALL} transform="rotate({})"/>"#, -22 * s),
        3 => format!(r#"{TALL} transform="rotate({})"/>"#, 22 * s),
        4 => r#"<rect x="-3" y="-1.3" width="6" height="2.6" rx="1.3"/>"#.to_string(),
        _ => r##"<path d="M-2.8 1.2q2.8-4 5.6 0" fill="none" stroke="#fff" stroke-width="2.4" stroke-linecap="round"/>"##.to_string(),
    }
}

/// The visor rectangle, and for gummy and plush a soft light on its top.
fn visor_rects(at: &str, finish: Finish) -> String {
    let light = if finish == Finish::Flat {
        String::new()
    } else {
        format!(r#"<rect {at} fill="url(#sk-visor)"/>"#)
    };
    format!(r#"<rect {at} fill="{VISOR}"/>{light}"#)
}

/// The visor behind two eyes `gap` from `x`, on the line `y`: 1.6 around the eyes, round at the ends.
fn visor(x: f64, y: f64, gap: f64, (w, ht, mid): (f64, f64, f64), finish: Finish) -> String {
    let vw = (2.0 * gap + w + 3.2).min(21.0);
    let vh = ht + 3.2;
    let r = (vh / 2.0).min(3.5);
    let at = format!(
        r#"x="{}" y="{}" width="{}" height="{}" rx="{}""#,
        num(x - vw / 2.0),
        num(y + mid - vh / 2.0),
        num(vw),
        num(vh),
        num(r)
    );
    visor_rects(&at, finish)
}

#[derive(Clone, Copy)]
enum Blend {
    Overlay,
    HardLight,
}

fn to_linear(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn to_srgb(c: f64) -> f64 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// One channel of `shade` blended on `base`. Each is an sRGB value, 0 to 1.
fn blend(mode: Blend, base: f64, shade: f64) -> f64 {
    let hard_light = |cb: f64, cs: f64| {
        if cs <= 0.5 {
            cb * 2.0 * cs
        } else {
            1.0 - (1.0 - cb) * (2.0 - 2.0 * cs)
        }
    };
    let apply = |cb: f64, cs: f64| match mode {
        Blend::HardLight => hard_light(cb, cs),
        Blend::Overlay => hard_light(cs, cb),
    };
    if BLEND_LINEAR {
        to_srgb(apply(to_linear(base), to_linear(shade)))
    } else {
        apply(base, shade)
    }
}

/// The grey shade gradients of the reference: offset and grey level.
const SHADE_GUMMY: [(f64, u8); 4] = [(0.0, 0xa8), (0.35, 0x86), (0.7, 0x76), (1.0, 0x3a)];
const SHADE_PLUSH: [(f64, u8); 5] = [
    (0.0, 0xff),
    (0.3, 0xd8),
    (0.55, 0xbc),
    (0.8, 0x8c),
    (1.0, 0x4a),
];
const SHADE_BAND: [(f64, u8); 3] = [(0.0, 0xc4), (0.5, 0x8a), (1.0, 0x6a)];

/// The stops of a grey `shade` gradient blended on the color `base`. The blend
/// is not linear, so each part of the gradient gets a stop every 1/40 or less.
fn blended_stops(base: [u8; 3], shade: &[(f64, u8)], mode: Blend) -> String {
    let mut out = String::new();
    let mut stop = |offset: f64, grey: f64| {
        let c = base.map(|v| {
            (blend(mode, f64::from(v) / 255.0, grey / 255.0).clamp(0.0, 1.0) * 255.0).round() as u8
        });
        let offset = (offset * 10000.0).round() / 10000.0;
        let _ = write!(
            out,
            r#"<stop offset="{}" stop-color="{}"/>"#,
            num(offset),
            hex(c)
        );
    };
    for pair in shade.windows(2) {
        let ((o0, g0), (o1, g1)) = (pair[0], pair[1]);
        let steps = ((o1 - o0) * 40.0).ceil().max(1.0) as u32;
        for i in 0..steps {
            let t = f64::from(i) / f64::from(steps);
            stop(
                o0 + (o1 - o0) * t,
                f64::from(g0) + (f64::from(g1) - f64::from(g0)) * t,
            );
        }
    }
    if let Some(&(offset, grey)) = shade.last() {
        stop(offset, f64::from(grey));
    }
    out
}

const VISOR_LIGHT: &str = r##"<linearGradient id="sk-visor" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#fff" stop-opacity=".16"/><stop offset=".5" stop-color="#fff" stop-opacity="0"/></linearGradient>"##;

const SHADE_WHITE: &str = r##"<radialGradient id="sk-shade-white" cx=".36" cy=".28" r=".8"><stop offset="0" stop-color="#fff"/><stop offset=".55" stop-color="#eef0f4"/><stop offset="1" stop-color="#aeb6c4"/></radialGradient>"##;

const BUTTON: &str = r##"<radialGradient id="sk-button" gradientUnits="userSpaceOnUse" cx="15.3" cy="7.4" r="2.6"><stop offset="0" stop-color="#fff2b0"/><stop offset=".45" stop-color="#f4c430"/><stop offset="1" stop-color="#b8860b"/></radialGradient>"##;

/// Gummy: a lit inner rim at the bottom, a dark inner rim at the top, a specular gloss and a drop shadow.
const FILTER_GUMMY: &str = r##"<filter id="sk-gummy" x="-25%" y="-25%" width="150%" height="160%" color-interpolation-filters="sRGB">
<feGaussianBlur in="SourceAlpha" stdDeviation="1.6" result="soft"/>
<feOffset in="soft" dy="-1.8" result="up"/>
<feComposite in="SourceAlpha" in2="up" operator="out" result="rim0"/>
<feGaussianBlur in="rim0" stdDeviation=".7" result="rim1"/>
<feComposite in="rim1" in2="SourceAlpha" operator="in" result="rim"/>
<feFlood flood-color="#fff" flood-opacity=".38"/>
<feComposite in2="rim" operator="in" result="glow"/>
<feOffset in="soft" dy="1.4" result="down"/>
<feComposite in="SourceAlpha" in2="down" operator="out" result="top0"/>
<feGaussianBlur in="top0" stdDeviation=".7" result="top1"/>
<feComposite in="top1" in2="SourceAlpha" operator="in" result="toprim"/>
<feFlood flood-color="#000" flood-opacity=".3"/>
<feComposite in2="toprim" operator="in" result="dark"/>
<feGaussianBlur in="SourceAlpha" stdDeviation="3.2" result="bump"/>
<feSpecularLighting in="bump" surfaceScale="2.4" specularConstant=".75" specularExponent="34" lighting-color="#fff" result="spec"><fePointLight x="10" y="4" z="22"/></feSpecularLighting>
<feGaussianBlur in="spec" stdDeviation=".5" result="spec2"/>
<feComposite in="spec2" in2="SourceAlpha" operator="in" result="gloss"/>
<feMerge result="body"><feMergeNode in="SourceGraphic"/><feMergeNode in="dark"/><feMergeNode in="glow"/><feMergeNode in="gloss"/></feMerge>
<feGaussianBlur in="SourceAlpha" stdDeviation="1.4" result="sb"/>
<feOffset in="sb" dy="1.8" result="so"/>
<feFlood flood-color="#000" flood-opacity=".32"/>
<feComposite in2="so" operator="in" result="shadow"/>
<feMerge><feMergeNode in="shadow"/><feMergeNode in="body"/></feMerge>
</filter>"##;

/// Plush: three fur layers (a faint halo, long fur, a short core), a grain and a contact shadow.
/// `map` is the noise with full alpha. resvg reads a displacement map as premultiplied
/// values, so the noise's own alpha moves all the fur down and right.
const FILTER_PLUSH: &str = r##"<filter id="sk-plush" x="-30%" y="-30%" width="160%" height="160%" color-interpolation-filters="sRGB">
<feTurbulence type="fractalNoise" baseFrequency="1.15" numOctaves="4" seed="11" result="noise"/>
<feColorMatrix in="noise" type="matrix" values="1 0 0 0 0 0 1 0 0 0 0 0 1 0 0 0 0 0 0 1" result="map"/>
<feDisplacementMap in="SourceGraphic" in2="map" scale="6" xChannelSelector="R" yChannelSelector="G" result="far"/>
<feGaussianBlur in="far" stdDeviation=".8" result="far2"/>
<feComponentTransfer in="far2" result="fluff1"><feFuncA type="linear" slope=".55"/></feComponentTransfer>
<feDisplacementMap in="SourceGraphic" in2="map" scale="4.2" xChannelSelector="G" yChannelSelector="R" result="long"/>
<feGaussianBlur in="long" stdDeviation=".35" result="fluff2"/>
<feDisplacementMap in="SourceGraphic" in2="map" scale="2" xChannelSelector="R" yChannelSelector="G" result="core"/>
<feGaussianBlur in="core" stdDeviation=".15" result="core2"/>
<feMerge result="fluff"><feMergeNode in="fluff1"/><feMergeNode in="fluff2"/><feMergeNode in="core2"/></feMerge>
<feTurbulence type="fractalNoise" baseFrequency="1.3 .9" numOctaves="2" seed="5" result="grain"/>
<feColorMatrix in="grain" type="saturate" values="0" result="gg"/>
<feGaussianBlur in="gg" stdDeviation=".2" result="gb"/>
<feComponentTransfer in="gb" result="g"><feFuncR type="linear" slope=".55" intercept=".22"/><feFuncG type="linear" slope=".55" intercept=".22"/><feFuncB type="linear" slope=".55" intercept=".22"/></feComponentTransfer>
<feBlend in="g" in2="fluff" mode="soft-light" result="furred"/>
<feComposite in="furred" in2="fluff" operator="in" result="toy"/>
<feGaussianBlur in="SourceAlpha" stdDeviation="1.8" result="sb"/>
<feOffset in="sb" dy="1.8" result="so"/>
<feFlood flood-color="#000" flood-opacity=".22"/>
<feComposite in2="so" operator="in" result="shadow"/>
<feMerge><feMergeNode in="shadow"/><feMergeNode in="toy"/></feMerge>
</filter>"##;

/// The short felt pile of the Admiral's band and button.
const FILTER_PILE: &str = r##"<filter id="sk-pile" x="-60%" y="-80%" width="220%" height="260%" color-interpolation-filters="sRGB">
<feTurbulence type="fractalNoise" baseFrequency="1.6" numOctaves="4" seed="31" result="noise"/>
<feColorMatrix in="noise" type="matrix" values="1 0 0 0 0 0 1 0 0 0 0 0 1 0 0 0 0 0 0 1" result="map"/>
<feDisplacementMap in="SourceGraphic" in2="map" scale="1.5" xChannelSelector="R" yChannelSelector="G" result="far"/>
<feGaussianBlur in="far" stdDeviation=".3" result="far2"/>
<feComponentTransfer in="far2" result="fluff1"><feFuncA type="linear" slope=".55"/></feComponentTransfer>
<feDisplacementMap in="SourceGraphic" in2="map" scale=".7" xChannelSelector="G" yChannelSelector="R" result="core"/>
<feGaussianBlur in="core" stdDeviation=".08" result="core2"/>
<feMerge result="fluff"><feMergeNode in="fluff1"/><feMergeNode in="core2"/></feMerge>
<feTurbulence type="fractalNoise" baseFrequency="2.2 1.4" numOctaves="2" seed="9" result="grain"/>
<feColorMatrix in="grain" type="saturate" values="0" result="gg"/>
<feGaussianBlur in="gg" stdDeviation=".12" result="gb"/>
<feComponentTransfer in="gb" result="g"><feFuncR type="linear" slope=".6" intercept=".2"/><feFuncG type="linear" slope=".6" intercept=".2"/><feFuncB type="linear" slope=".6" intercept=".2"/></feComponentTransfer>
<feBlend in="g" in2="fluff" mode="soft-light" result="furred"/>
<feComposite in="furred" in2="fluff" operator="in" result="toy"/>
<feGaussianBlur in="SourceAlpha" stdDeviation=".6" result="sb"/>
<feOffset in="sb" dy=".6" result="so"/>
<feFlood flood-color="#000" flood-opacity=".28"/>
<feComposite in2="so" operator="in" result="shadow"/>
<feMerge><feMergeNode in="shadow"/><feMergeNode in="toy"/></feMerge>
</filter>"##;

/// Lifts the band's color back after the pile dulls it.
const FILTER_BAND_LIFT: &str = r##"<filter id="sk-band-lift" x="-20%" y="-60%" width="140%" height="220%" color-interpolation-filters="sRGB">
<feColorMatrix type="saturate" values="1.3"/>
<feComponentTransfer><feFuncR type="linear" slope="1.3"/><feFuncG type="linear" slope="1.3"/><feFuncB type="linear" slope="1.3"/></feComponentTransfer>
</filter>"##;

fn filter_of(finish: Finish) -> &'static str {
    match finish {
        Finish::Flat => "",
        Finish::Gummy => FILTER_GUMMY,
        Finish::Plush => FILTER_PLUSH,
    }
}

/// The document: the 64-unit viewBox, the definitions and the drawing.
fn document(defs: &str, drawing: &str) -> String {
    let defs = if defs.is_empty() {
        String::new()
    } else {
        format!("<defs>{defs}</defs>")
    };
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="-16 -16 64 64" width="64" height="64">{defs}{drawing}</svg>"#
    )
}

/// The body. Gummy and plush put the shaded body on the plain one, in the finish's filter.
fn body(shape: &str, fill: &str, finish: Finish) -> String {
    let flat = format!(
        r#"<path d="{shape}" fill="{fill}" stroke="{fill}" stroke-width="3" stroke-linejoin="round"/>"#
    );
    if finish == Finish::Flat {
        return flat;
    }
    format!(
        r#"<g filter="url(#sk-{})">{flat}<path d="{shape}" fill="url(#sk-body)" stroke="url(#sk-body)" stroke-width="3" stroke-linejoin="round"/></g>"#,
        finish.as_str()
    )
}

/// The body's shade blended on its color, in the face's 32-unit grid.
fn body_gradient(fill: [u8; 3], finish: Finish) -> String {
    let (at, stops) = match finish {
        Finish::Flat => return String::new(),
        Finish::Gummy => (
            r#"cx="12" cy="10" r="19""#,
            blended_stops(fill, &SHADE_GUMMY, Blend::HardLight),
        ),
        Finish::Plush => (
            r#"cx="13.5" cy="11.5" r="17.5""#,
            blended_stops(fill, &SHADE_PLUSH, Blend::Overlay),
        ),
    };
    format!(
        r#"<radialGradient id="sk-body" gradientUnits="userSpaceOnUse" {at}>{stops}</radialGradient>"#
    )
}

/// How a face holds itself on the Mission control board.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Pose {
    /// A waiting face holds a turn toward the task it waits on: -1 left, 1
    /// right. 0: the face looks ahead.
    pub turn: i8,
    /// A done face shuts its eyes.
    pub shut: bool,
}

/// What a face shows at one moment: the keyframes of `sk-lean`,
/// `sk-capslide`, `sk-slide` and `sk-blink` of `styles/skippers.css`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct Stance {
    /// The front is turned to a side: -1 left, 1 right. 0: it is not.
    pub side: i8,
    /// The front is up. Only with `side` 0.
    pub up: bool,
    /// The move is half done: one of the two steps in or out.
    pub half: bool,
    /// The head and the Admiral's cap move with the front, as in a turn of
    /// its own. `false`: only the front moves, as a waiting face on the board
    /// holds it.
    pub lean: bool,
    /// The eyes are shut.
    pub shut: bool,
}

impl From<Pose> for Stance {
    fn from(pose: Pose) -> Stance {
        Stance {
            side: pose.turn.signum(),
            shut: pose.shut,
            ..Stance::default()
        }
    }
}

impl Stance {
    /// How much of the move is done.
    fn k(self) -> f64 {
        if self.half { 0.5 } else { 1.0 }
    }

    /// A move to a side: `by` units, and `narrow` less wide around `cx`.
    fn slide(self, by: f64, narrow: f64, cx: f64) -> String {
        let k = self.k();
        format!(
            r#" transform="translate({} 0) scale({} 1) translate({} 0)""#,
            num(by * f64::from(self.side) * k + cx),
            num(1.0 - narrow * k),
            num(-cx)
        )
    }

    /// A move up by `by` units.
    fn lift(self, by: f64) -> String {
        format!(r#" transform="translate(0 {})""#, num(-by * self.k()))
    }

    /// The whole head: 0.45 units to the side and 3% narrower around the middle.
    fn head(self) -> String {
        if !self.lean || self.side == 0 {
            return String::new();
        }
        self.slide(0.45, 0.03, 16.0)
    }

    /// The Admiral's crown and band: 0.5 units to the side and 3% narrower, or 0.5 up.
    fn cap(self) -> String {
        match (self.lean, self.side, self.up) {
            (false, ..) | (true, 0, false) => String::new(),
            (true, 0, true) => self.lift(0.5),
            _ => self.slide(0.5, 0.03, 16.0),
        }
    }

    /// The visor, the eyes and the Admiral's button: 1.5 units to the side
    /// and 8% narrower around `cx`, or 1 up.
    fn front(self, cx: f64) -> String {
        match (self.side, self.up) {
            (0, false) => String::new(),
            (0, true) => self.lift(1.0),
            _ => self.slide(1.5, 0.08, cx),
        }
    }

    /// The eyes, a tenth as high around `cy`.
    fn eyes(self, cy: f64) -> String {
        if !self.shut {
            return String::new();
        }
        format!(
            r#" transform="translate(0 {}) scale(1 .1) translate(0 {})""#,
            num(cy),
            num(-cy)
        )
    }
}

/// The hash that gives a face its shape and its rhythm. `seed`: another face
/// for the same name; `None` or 0 gives the face of the name.
pub fn face_hash(name: &str, seed: Option<u32>) -> u32 {
    match seed {
        Some(seed) if seed != 0 => hash(&format!("{name}#{seed}")),
        _ => hash(name),
    }
}

/// Art choices shared by the standalone SVG and the animated layers.
struct Features {
    shape: usize,
    style: usize,
    tilt: i8,
    gap: usize,
    look: i8,
}

impl Features {
    fn of(h: u32) -> Self {
        Self {
            shape: (h % 8) as usize,
            style: ((h >> 3) % 6) as usize,
            tilt: (((h >> 6) % 9) as i8 - 4) * 2,
            gap: ((h >> 10) % 3) as usize,
            look: ((h >> 12) % 3) as i8 - 1,
        }
    }
}

/// A project or fleet Skipper's face. `name` is the scope the reference
/// hashes: a project's name or `fleet:<name>`. `seed` picks another face for
/// the same name; `None` or 0 gives the face of the name. `color` is the body
/// color, "#rrggbb".
pub fn skipper_svg(name: &str, seed: Option<u32>, color: &str, finish: Finish) -> String {
    skipper_svg_in(name, seed, color, finish, Stance::default())
}

/// `skipper_svg` in a Mission control state. The board draws with `motion` now; this stays for a still picture.
#[allow(dead_code)]
pub fn skipper_svg_posed(
    name: &str,
    seed: Option<u32>,
    color: &str,
    finish: Finish,
    pose: Pose,
) -> String {
    skipper_svg_in(name, seed, color, finish, pose.into())
}

/// `skipper_svg` at one moment of its blink and its turn.
pub fn skipper_svg_in(
    name: &str,
    seed: Option<u32>,
    color: &str,
    finish: Finish,
    pose: Stance,
) -> String {
    let Features { shape, style, tilt, gap, look } = Features::of(face_hash(name, seed));
    let (shape, y) = BODIES[shape];
    let gap = 4.5 + gap as f64;
    let look = f64::from(look);
    let fill = fill_of(color);

    let at = |s: i32| {
        format!(
            r#"<g transform="translate({} {})">{}</g>"#,
            num(16.0 + look + f64::from(s) * gap),
            num(y),
            eye(style, s)
        )
    };
    let drawing = format!(
        r##"<g{}><g transform="rotate({tilt} 16 16)">{}<g{}>{}<g fill="#fff"{}>{}{}</g></g></g></g>"##,
        pose.head(),
        body(shape, &hex(fill), finish),
        pose.front(16.0 + look),
        visor(16.0 + look, y, gap, EYES[style], finish),
        // The middle of the eyes' own box.
        pose.eyes(y + EYES[style].2),
        at(-1),
        at(1)
    );
    let defs = match finish {
        Finish::Flat => String::new(),
        _ => format!(
            "{VISOR_LIGHT}{}{}",
            body_gradient(fill, finish),
            filter_of(finish)
        ),
    };
    document(&defs, &drawing)
}

/// The Admiral: the Skiff mascot's head. A wide white head, the visor with two
/// tall eyes, and a sailor cap: a white crown, a band in the body color and a
/// gold button. The reference draws one Admiral, so `seed` changes nothing.
pub fn admiral_svg(seed: Option<u32>, color: &str, finish: Finish) -> String {
    admiral_svg_in(seed, color, finish, Stance::default())
}

/// `admiral_svg` in a Mission control state. The board draws with `motion` now; this stays for a still picture.
#[allow(dead_code)]
pub fn admiral_svg_posed(seed: Option<u32>, color: &str, finish: Finish, pose: Pose) -> String {
    admiral_svg_in(seed, color, finish, pose.into())
}

/// `admiral_svg` at one moment of its blink and its turn.
pub fn admiral_svg_in(_seed: Option<u32>, color: &str, finish: Finish, pose: Stance) -> String {
    let (defs, head, cap, front) = admiral_parts(color, finish, pose);
    let drawing = format!(
        "<g{}>{head}<g{}>{cap}</g><g{}>{front}</g></g>",
        pose.head(), pose.cap(), pose.front(16.0)
    );
    document(&defs, &drawing)
}

fn admiral_parts(color: &str, finish: Finish, pose: Stance) -> (String, String, String, String) {
    const HEAD: &str = r#"<rect x="2.4" y="10.6" width="27.2" height="19.4" rx="8""#;
    const CROWN: &str = r#"<path d="M4.6 9.4C5.4 4.6 10 2 16 2s10.6 2.6 11.4 7.4z""#;
    const BAND_AT: &str = r#"x="4.2" y="8" width="23.6" height="4.4" rx="1.8""#;
    const BUTTON_AT: &str = r#"cx="16" cy="8.2" r="1.9""#;
    const VISOR_AT: &str = r#"x="5.6" y="15.2" width="20.8" height="11.6" rx="4.8""#;
    const EYES: &str = r##"<g fill="#fff"><rect x="9.2" y="17.6" width="3.4" height="6.6" rx="1.7"/><rect x="19.4" y="17.6" width="3.4" height="6.6" rx="1.7"/></g>"##;

    let edge = format!(r#" stroke="{VISOR}" stroke-width="1.6" stroke-linejoin="round""#);
    let pile_edge = format!(r#"stroke="{VISOR}" stroke-width=".9" stroke-linejoin="round""#);
    let fill = fill_of(color);

    // A white part. Gummy keeps the ink edge, inside the filter, and plush drops
    // it. Each puts a white shade on the part.
    let white = |el: &str| match finish {
        Finish::Flat => format!(r##"{el} fill="#fff"{edge}/>"##),
        Finish::Gummy => format!(
            r##"<g filter="url(#sk-gummy)">{el} fill="#fff"{edge}/>{el} fill="url(#sk-shade-white)"/></g>"##
        ),
        Finish::Plush => format!(
            r##"<g filter="url(#sk-plush)">{el} fill="#fff"/>{el} fill="url(#sk-shade-white)"/></g>"##
        ),
    };

    // Plush: the band in a short felt pile with a top-lit shade, and the button a
    // plush gold ball with a stitched ring. Other finishes: flat.
    let (band, button) = if finish == Finish::Plush {
        (
            format!(
                r#"<g filter="url(#sk-band-lift)"><g filter="url(#sk-pile)"><rect {BAND_AT} fill="url(#sk-band)" stroke="url(#sk-band-edge)" stroke-width=".9" stroke-linejoin="round"/></g></g>"#
            ),
            format!(
                r##"<g filter="url(#sk-pile)"><circle {BUTTON_AT} fill="url(#sk-button)" {pile_edge}/></g><circle cx="16" cy="8.2" r="1.25" fill="none" stroke="#8a5a00" stroke-width=".2" stroke-dasharray=".45 .3" opacity=".75"/>"##
            ),
        )
    } else {
        (
            format!(r#"<rect {BAND_AT} fill="{}"{edge}/>"#, hex(fill)),
            format!(r##"<circle {BUTTON_AT} fill="#f4c430"{edge}/>"##),
        )
    };

    // The crown and the band stay back in a turn. The front moves as one: the
    // button, the visor and the eyes. The eyes stand 20.9 units down, and the
    // middle of each group is at 16.
    let front = format!(
        "{button}{}<g{}>{EYES}</g>",
        visor_rects(VISOR_AT, finish),
        pose.eyes(20.9)
    );
    let defs = match finish {
        Finish::Flat => String::new(),
        Finish::Gummy => format!("{VISOR_LIGHT}{SHADE_WHITE}{FILTER_GUMMY}"),
        Finish::Plush => {
            // The band's shade, hard-light on the band's color and on its ink edge.
            let band_gradient = |id: &str, base: [u8; 3]| {
                format!(
                    r#"<linearGradient id="{id}" gradientUnits="userSpaceOnUse" x1="0" y1="7.2" x2="0" y2="13.2">{}</linearGradient>"#,
                    blended_stops(base, &SHADE_BAND, Blend::HardLight)
                )
            };
            let ink = parse_hex(VISOR).unwrap_or_default();
            format!(
                "{VISOR_LIGHT}{SHADE_WHITE}{BUTTON}{}{}{FILTER_PLUSH}{FILTER_PILE}{FILTER_BAND_LIFT}",
                band_gradient("sk-band", fill),
                band_gradient("sk-band-edge", ink)
            )
        }
    };
    (defs, white(HEAD), format!("{}{band}", white(CROWN)), front)
}
