//! App colors from a terminal theme, as `apps/desktop/src/appearance/appTheme.ts`
//! derives them: surfaces step from the background toward the foreground,
//! text steps back, and the states take the theme's blue, yellow and red.
use std::collections::BTreeMap;

use gpui::{
    App, Hsla,
    base::{SemanticThemeTokens, ShadowTokens, Theme, ThemeAppearance},
    px, rgb,
};
use skiff_core::theme::{DEFAULT_THEME, TerminalTheme};

/// The roles of `styles/tokens.css`, as 0xRRGGBB.
#[derive(Clone, Copy, PartialEq)]
pub struct Tokens {
    pub bg: u32,
    pub bg_deep: u32,
    pub bg_panel: u32,
    pub bg_raised: u32,
    pub rule: u32,
    pub rule_strong: u32,
    pub frame: u32,
    pub head: u32,
    pub item: u32,
    pub sel_bar: u32,
    pub text: u32,
    pub text_2: u32,
    pub text_3: u32,
    pub text_dim: u32,
    pub working: u32,
    pub waiting: u32,
    pub waiting_text: u32,
    pub waiting_bg: u32,
    pub done: u32,
    pub error: u32,
    /// `--error-text`, `--danger` and `--danger-text`: a destructive item and the last confirm's button.
    pub error_text: u32,
    pub danger: u32,
    pub danger_text: u32,
    /// `--ok`: the square of a thing that is in place.
    pub ok: u32,
    pub project_default: u32,
    pub light: bool,
    /// The surfaces under the text while the glass is on: a panel, a row
    /// under the pointer on it, and a terminal's head.
    pub glass: Option<[u32; 3]>,
}

pub const SMALL_RADIUS: f32 = 4.;
pub const CONTROL_RADIUS: f32 = 6.;
pub const BODY_SIZE: f32 = 13.;
pub const LABEL_SIZE: f32 = 12.;

struct InstalledTheme(Tokens);
impl gpui::Global for InstalledTheme {}

impl Tokens {
    /// Install only the app palette. Scoped controls use the same roles on their own tokens.
    pub fn install(&self, cx: &mut App) {
        if cx
            .try_global::<InstalledTheme>()
            .is_some_and(|old| old.0 == *self)
        {
            return;
        }
        let theme = Theme::global_mut(cx);
        theme.appearance = if self.light {
            ThemeAppearance::Light
        } else {
            ThemeAppearance::Dark
        };
        theme.tokens = self.semantic_tokens();
        cx.set_global(InstalledTheme(*self));
    }

    fn semantic_tokens(&self) -> SemanticThemeTokens {
        let mut tokens = SemanticThemeTokens::default();
        let c = &mut tokens.colors;
        c.background = rgb(self.bg).into();
        c.foreground = rgb(self.text).into();
        c.surface = rgb(self.bg_panel).into();
        c.surface_foreground = c.foreground;
        c.primary = c.foreground;
        c.primary_foreground = c.background;
        c.secondary = self.btn_fill();
        c.secondary_foreground = c.foreground;
        c.muted = rgb(self.bg_raised).into();
        c.muted_foreground = rgb(self.text_3).into();
        c.accent = rgb(self.working).into();
        c.accent_foreground = rgb(
            if contrast(self.working, 0) > contrast(self.working, 0xffffff) {
                0
            } else {
                0xffffff
            },
        )
        .into();
        c.destructive = rgb(self.danger).into();
        c.destructive_foreground = rgb(self.danger_text).into();
        c.border = rgb(self.rule).into();
        c.input = rgb(self.bg_deep).into();
        c.ring = rgb(self.text_3).into();
        c.selection = self.input_selection();
        tokens.shadow = ShadowTokens::elevations(Hsla {
            a: 0.18,
            ..self.scrim()
        });
        tokens.radius.sm = px(SMALL_RADIUS);
        tokens.radius.md = px(CONTROL_RADIUS);
        let ty = &mut tokens.typography;
        ty.sans = "Inter".into();
        ty.mono = "JetBrains Mono".into();
        for (style, size) in [
            (&mut ty.xs, 11.),
            (&mut ty.sm, LABEL_SIZE),
            (&mut ty.md, BODY_SIZE),
            (&mut ty.lg, 16.),
            (&mut ty.xl, 20.),
            (&mut ty.mono_md, BODY_SIZE),
        ] {
            style.size = px(size);
            style.line_height = px(size * 1.5);
        }
        tokens
    }

    pub fn input_selection(&self) -> Hsla {
        Hsla {
            a: 0.35,
            ..Hsla::from(rgb(self.working))
        }
    }

    pub fn btn_press(&self) -> Hsla {
        Hsla {
            a: 0.14,
            ..Hsla::from(rgb(self.text))
        }
    }

    pub fn main_hover(&self) -> Hsla {
        rgb(mix(self.text, self.bg, 0.14)).into()
    }

    pub fn checked_fill(&self) -> Hsla {
        Hsla {
            a: 0.25,
            ..Hsla::from(rgb(self.text))
        }
    }

    pub fn watch_ink(&self) -> u32 {
        self.ink(0x3fd0b4)
    }

    pub fn group_ink_at(&self, index: usize) -> u32 {
        const COLORS: [u32; 6] = [0x9ec1ff, 0xf28fd0, 0x7ee0cb, 0xe0c07e, 0xff9e7a, 0xc3e88d];
        self.ink(COLORS[index % COLORS.len()])
    }

    /// `--hover` and `--press`: one faint step over an item.
    pub fn hover(&self) -> gpui::Hsla {
        overlay(self.light, 0.05)
    }
    /// The current row's fill: the text at 7% over the item.
    pub fn row_sel(&self) -> gpui::Hsla {
        let mut c: gpui::Hsla = gpui::rgb(self.text).into();
        c.a = 0.07;
        c
    }
    /// `--scrim`: the ground under a modal.
    pub fn scrim(&self) -> gpui::Hsla {
        let mut c: gpui::Hsla = gpui::rgb(if self.light { 0 } else { 0x05070a }).into();
        c.a = if self.light { 0.32 } else { 0.72 };
        c
    }
    /// `--btn-fill`: the fill of a quiet button under the pointer.
    pub fn btn_fill(&self) -> gpui::Hsla {
        let mut c: gpui::Hsla = gpui::rgb(self.text).into();
        c.a = 0.08;
        c
    }
    /// The color of a mark (icon, project letters) readable on the surfaces: 3:1.
    pub fn ink(&self, c: u32) -> u32 {
        let mut on = vec![self.bg, self.bg_panel, self.bg_raised, self.head];
        on.extend(self.glass.iter().flatten());
        readable(c, &on, 3.)
    }
}

/// Keep the same default when projects move in the tree or another Host opens.
pub fn project_color(name: &str, configured: Option<&str>) -> u32 {
    const COLORS: [u32; 8] = [
        0xf28fd0, 0x7ee0cb, 0xeba7cc, 0xc3e88d,
        0xff9e7a, 0x99d8dc, 0xd6c6ff, 0xb69cff,
    ];
    configured.and_then(hex).unwrap_or_else(|| {
        // Use the high bits for the swatch and the low bits for its tint.
        let hash = crate::face::hash(name);
        let swatch = COLORS[(hash >> 29) as usize];
        mix(swatch, 0xffffff, f64::from(hash & 0xff) / 255. * 0.2)
    })
}

fn overlay(light: bool, alpha: f32) -> gpui::Hsla {
    let mut c: gpui::Hsla = gpui::rgb(if light { 0 } else { 0xffffff }).into();
    c.a = alpha;
    c
}

/// A terminal's colors: the theme's 16 ANSI colors, text and ground.
#[derive(Clone)]
pub struct TermColors {
    pub fg: u32,
    pub bg: u32,
    pub cursor: u32,
    pub cursor_fg: u32,
    pub selection: u32,
    pub selection_fg: Option<u32>,
    pub ansi: [u32; 16],
}

pub fn hex(s: &str) -> Option<u32> {
    let s = s.trim().strip_prefix('#')?;
    (s.len() >= 6).then(|| u32::from_str_radix(&s[..6], 16).ok())?
}

fn parts(c: u32) -> [f64; 3] {
    [
        (c >> 16 & 255) as f64,
        (c >> 8 & 255) as f64,
        (c & 255) as f64,
    ]
}

pub fn mix(a: u32, b: u32, t: f64) -> u32 {
    let (x, y) = (parts(a), parts(b));
    let v = |i: usize| (x[i] + (y[i] - x[i]) * t).round().clamp(0., 255.) as u32;
    v(0) << 16 | v(1) << 8 | v(2)
}

fn luminance(c: u32) -> f64 {
    let lin = |v: f64| {
        let c = v / 255.;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let [r, g, b] = parts(c);
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

fn contrast(a: u32, b: u32) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

pub fn is_light(bg: u32) -> bool {
    contrast(0, bg) > contrast(0xffffff, bg)
}

pub fn readable(c: u32, on: &[u32], ratio: f64) -> u32 {
    let end = if is_light(on[0]) { 0 } else { 0xffffff };
    (0..=100)
        .map(|i| mix(c, end, i as f64 / 100.))
        .find(|&candidate| on.iter().all(|&bg| contrast(candidate, bg) >= ratio))
        .unwrap_or(end)
}

/// The least contrast a terminal gives any color on the glass.
pub const GLASS_CONTRAST: f64 = 4.5;

thread_local! {
    /// `cell_text` by text, ground and ratio: a frame asks for the same few colors in every cell.
    static CELL_TEXT: std::cell::RefCell<std::collections::HashMap<(u32, u32, u32), u32>> =
        Default::default();
}

/// xterm's `minimumContrastRatio`: `fg` moved toward black or white in
/// steps of a tenth until it has `ratio` on `bg`. When the near end does not
/// reach it, the far end is tried, and the better of the two holds.
pub fn cell_text(fg: u32, bg: u32, ratio: f64) -> u32 {
    if ratio <= 1. || contrast(fg, bg) >= ratio {
        return fg;
    }
    let key = (fg, bg, (ratio * 100.) as u32);
    if let Some(c) = CELL_TEXT.with_borrow(|kept| kept.get(&key).copied()) {
        return c;
    }
    let walk = |up: bool| {
        let mut c = parts(fg);
        let pack = |c: [f64; 3]| (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32;
        while contrast(pack(c), bg) < ratio && c.iter().any(|&v| if up { v < 255. } else { v > 0. })
        {
            c = c.map(|v| {
                if up {
                    (v + ((255. - v) * 0.1).ceil()).min(255.)
                } else {
                    v - (v * 0.1).ceil()
                }
            });
        }
        pack(c)
    };
    let darker = luminance(fg) < luminance(bg);
    let near = walk(!darker);
    let out = if contrast(near, bg) >= ratio {
        near
    } else {
        let far = walk(darker);
        if contrast(near, bg) > contrast(far, bg) {
            near
        } else {
            far
        }
    };
    CELL_TEXT.with_borrow_mut(|kept| {
        if kept.len() > 4096 {
            kept.clear();
        }
        kept.insert(key, out);
    });
    out
}

/// The text of one terminal cell. `ground`: the color under it. `min`: the
/// terminal's least contrast. Dim text takes half of that and is drawn at
/// half strength, as xterm draws it. `glass`: the cell stands on the pane's
/// own clear ground, where dim text gets the strength that reads.
pub fn cell_ink(fg: u32, ground: u32, min: f64, dim: bool, glass: bool) -> u32 {
    if !dim {
        return cell_text(fg, ground, min);
    }
    let text = cell_text(fg, ground, min / 2.);
    let mut strength = 0.5;
    while glass && strength < 1. && contrast(mix(ground, text, strength), ground) < GLASS_CONTRAST {
        strength += 0.05;
    }
    mix(ground, text, strength.min(1.))
}

/// The saved app theme from Settings › Appearance.
pub fn app_theme(client_toml: Option<std::path::PathBuf>) -> Option<TerminalTheme> {
    let path = client_toml?;
    let settings = if path == skiff_core::config::client::path() {
        // Use the same schema checks and projects.toml fallback as the other preferences.
        skiff_core::config::client::load()
    } else {
        // Private mode can borrow a theme from an existing client file only.
        if !path.is_file() {
            return None;
        }
        skiff_core::config::client::load_from(&path.with_file_name("projects.toml"), &path)
    };
    let id = settings.ok()?.appearance.theme?;
    find(&id)
}

/// The default theme, for terminals that no theme is set for.
pub fn default_theme() -> TerminalTheme {
    find(DEFAULT_THEME).expect("the default theme is bundled")
}

/// `signatureColor`: a theme's main color, else its foreground.
pub fn signature(t: &TerminalTheme) -> String {
    t.main_color.clone().unwrap_or_else(|| t.foreground.clone())
}

/// Harbor: the startup colors from `styles/tokens.css`.
pub const HARBOR: Tokens = Tokens {
    bg: 0x0f1216,
    bg_deep: 0x0b0e12,
    bg_panel: 0x13171c,
    bg_raised: 0x1b2129,
    rule: 0x232a33,
    rule_strong: 0x2f3742,
    frame: 0x0b0e12,
    head: 0x0f1217,
    item: 0x13171c,
    sel_bar: 0xe6e8eb,
    text: 0xe6e8eb,
    text_2: 0xc3c9d1,
    text_3: 0x9aa3ae,
    text_dim: 0x7d8794,
    working: 0x6b9cff,
    waiting: 0xffb454,
    waiting_text: 0xffcf8a,
    waiting_bg: 0x2a1f0e,
    done: 0x9aa3ae,
    error: 0xff8a80,
    error_text: 0xffb3b3,
    danger: 0x7a2a2e,
    danger_text: 0xffe0e0,
    ok: 0x7ee0cb,
    project_default: 0xb69cff,
    light: false,
    glass: None,
};

pub fn find(id: &str) -> Option<TerminalTheme> {
    skiff_core::theme::list().into_iter().find(|t| t.id == id)
}

pub fn term_colors(t: &TerminalTheme) -> TermColors {
    let fg = hex(&t.foreground).unwrap_or(0xe6e8eb);
    let bg = hex(&t.background).unwrap_or(0x0f1216);
    let light = is_light(bg);
    let selection = t
        .selection
        .as_deref()
        .and_then(hex)
        .unwrap_or_else(|| mix(bg, fg, 0.25));
    let mut ansi = [0; 16];
    for (i, c) in ansi.iter_mut().enumerate() {
        *c = t.palette.get(i).and_then(|s| hex(s)).unwrap_or(fg);
    }
    TermColors {
        // `xtermTheme`: a light terminal's text has a contrast of 7 at least.
        fg: if light { readable(fg, &[bg], 7.) } else { fg },
        bg,
        cursor: t.cursor.as_deref().and_then(hex).unwrap_or(fg),
        cursor_fg: t.cursor_foreground.as_deref().and_then(hex).unwrap_or(bg),
        selection,
        selection_fg: t
            .selection_foreground
            .as_deref()
            .and_then(hex)
            .or_else(|| light.then(|| readable(fg, &[selection], 4.5))),
        ansi,
    }
}

/// `themeVars` of appTheme.ts, with the glass off.
pub fn tokens(t: &TerminalTheme) -> Tokens {
    tokens_on(t, 0)
}

/// `themeVars` of appTheme.ts, for a glass of `level`. On glass the text
/// stands on lighter or darker grounds too, and the dim text is held to the
/// same contrast as the gray.
pub fn tokens_on(t: &TerminalTheme, level: u8) -> Tokens {
    // The app colors come from the theme's own text color, not the terminal's readable one.
    let mut term = term_colors(t);
    term.fg = hex(&t.foreground).unwrap_or(term.fg);
    let (bg, fg) = (term.bg, term.fg);
    let p = term.ansi;
    let light = is_light(bg);
    let (red, yellow, blue, magenta) = (p[1], p[3], p[4], p[5]);
    let mut v: BTreeMap<&str, u32> = match &t.ui {
        Some(u) => from_ui(u, &term),
        None => BTreeMap::from([
            ("bg", bg),
            (
                "bg_deep",
                if light {
                    mix(bg, fg, 0.04)
                } else {
                    mix(bg, 0, 0.25)
                },
            ),
            ("bg_panel", mix(bg, fg, 0.05)),
            ("bg_raised", mix(bg, fg, 0.1)),
            ("rule", mix(bg, fg, 0.14)),
            ("rule_strong", mix(bg, fg, 0.22)),
            ("text", fg),
            ("text_2", mix(fg, bg, 0.15)),
            ("text_3", mix(fg, bg, 0.35)),
            ("text_dim", mix(fg, bg, 0.5)),
            ("working", blue),
            ("waiting", yellow),
            ("waiting_text", mix(yellow, fg, 0.3)),
            ("waiting_bg", mix(bg, yellow, 0.12)),
            ("done", mix(fg, bg, 0.35)),
            ("idle", mix(fg, bg, 0.5)),
            ("error", red),
            ("project_default", magenta),
        ]),
    };
    // The value scale: the frame is the darkest surface, the item the lightest.
    let mut scale = [v["bg"], v["bg_deep"], v["bg_panel"]];
    scale.sort_by(|a, b| contrast(0, *a).total_cmp(&contrast(0, *b)));
    let (frame, item) = (scale[0], scale[2]);
    v.insert("frame", frame);
    v.insert("item", item);
    v.insert("head", mix(frame, item, 0.5));
    let mut surfaces = vec![v["bg"], v["bg_panel"], v["bg_raised"], v["head"]];
    let glass =
        (level > 0).then(|| crate::glass::surfaces(item, bg, level, is_light(v["bg"])));
    surfaces.extend(glass.iter().flatten());
    for (k, min) in [
        ("text", 7.),
        ("text_2", 5.5),
        ("text_3", 4.5),
        ("text_dim", if glass.is_some() { GLASS_CONTRAST } else { 3.2 }),
        ("waiting_text", 4.5),
        ("done", 4.5),
        ("idle", 3.2),
        ("error", 4.5),
        ("working", 3.),
        ("waiting", 3.),
        ("project_default", 3.),
    ] {
        let c = readable(v[k], &surfaces, min);
        v.insert(k, c);
    }
    let light = is_light(v["bg"]);
    Tokens {
        bg: v["bg"],
        bg_deep: v["bg_deep"],
        bg_panel: v["bg_panel"],
        bg_raised: v["bg_raised"],
        rule: v["rule"],
        rule_strong: v["rule_strong"],
        frame,
        head: v["head"],
        item,
        sel_bar: v["text"],
        text: v["text"],
        text_2: v["text_2"],
        text_3: v["text_3"],
        text_dim: v["text_dim"],
        working: v["working"],
        waiting: v["waiting"],
        waiting_text: v["waiting_text"],
        waiting_bg: v["waiting_bg"],
        done: v["done"],
        error: v["error"],
        // `alerts` of appTheme.ts.
        error_text: {
            let error_bg = mix(v["bg"], v["error"], if light { 0.1 } else { 0.14 });
            let mut on = vec![error_bg];
            on.extend(&surfaces);
            readable(mix(v["error"], v["text"], 0.2), &on, 4.5)
        },
        danger: if light {
            mix(v["error"], 0, 0.15)
        } else {
            mix(v["bg"], v["error"], 0.45)
        },
        danger_text: if light {
            0xffffff
        } else {
            mix(0xffffff, v["error"], 0.12)
        },
        ok: readable(p[2], &surfaces, 3.),
        project_default: v["project_default"],
        light,
        glass,
    }
}

/// A theme file's own app colors (the `[ui]` table, shadcn names).
fn from_ui(u: &BTreeMap<String, String>, t: &TermColors) -> BTreeMap<&'static str, u32> {
    let get = |k: &str| u.get(k).and_then(|s| hex(s));
    let bg = get("background").unwrap_or(t.bg);
    let fg = get("foreground").unwrap_or(t.fg);
    let muted = get("mutedForeground").unwrap_or(mix(fg, bg, 0.45));
    let warning = get("warning").unwrap_or(t.ansi[3]);
    let border = get("border").unwrap_or(mix(bg, fg, 0.14));
    let deep = if is_light(bg) {
        mix(bg, fg, 0.04)
    } else {
        mix(bg, 0, 0.25)
    };
    BTreeMap::from([
        ("bg", bg),
        (
            "bg_deep",
            get("tertiary").or(get("sidebar")).unwrap_or(deep),
        ),
        (
            "bg_panel",
            get("sidebar").or(get("card")).unwrap_or(mix(bg, fg, 0.05)),
        ),
        (
            "bg_raised",
            get("secondary")
                .or(get("muted"))
                .unwrap_or(mix(bg, fg, 0.1)),
        ),
        ("rule", border),
        ("rule_strong", mix(border, fg, 0.12)),
        ("text", fg),
        (
            "text_2",
            get("sidebarForeground").unwrap_or(mix(fg, bg, 0.15)),
        ),
        ("text_3", mix(fg, muted, 0.5)),
        ("text_dim", muted),
        (
            "working",
            get("working").or(get("primary")).unwrap_or(t.ansi[4]),
        ),
        ("waiting", warning),
        ("waiting_text", mix(warning, fg, 0.3)),
        ("waiting_bg", mix(bg, warning, 0.12)),
        ("done", mix(fg, muted, 0.5)),
        ("idle", muted),
        ("error", get("destructive").unwrap_or(t.ansi[1])),
        ("project_default", get("primary").unwrap_or(t.ansi[5])),
    ])
}
