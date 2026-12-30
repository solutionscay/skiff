//! Glass, as `appearance/glass.ts` does it: how much of the ground behind the
//! app shows through it, from 0 (off) to 100. The person's setting wins, then
//! the value of the theme on screen, then off. Terminals are the clearest
//! surface. The bars, the lists and Settings are more solid. Menus and
//! dialogs stay solid.
//!
//! On macOS the ground is the desktop, blurred by the system. Elsewhere the
//! window stays solid, and the ground is a picture that Skiff draws
//! (`ground`). Colors only here: no surface is blurred on a frame.
mod ground;

use std::{collections::HashMap, path::PathBuf, sync::Arc};

use gpui::{
    AnyElement, Context, Hsla, IntoElement, ObjectFit, RenderImage, Styled, StyledImage, Window,
    WindowBackgroundAppearance, img, rgb,
};
use skiff_core::theme::TerminalTheme;

use crate::{
    Workspace,
    theme::{self, TermColors, Tokens},
    tree::rgba_of,
};

/// How much of the ground a terminal and a panel show at 100. At 60 they are 76% and 84% solid.
const PANE_CLEAR: f64 = 0.4;
const PANEL_CLEAR: f64 = 0.267;
/// A terminal with a light ground in a dark app, or the other way: nearly solid, else its ground turns gray.
const ODD_CLEAR: f64 = 0.08;
/// The darkest and the lightest gray the ground has, for a dark and a light
/// app. The picture stays in them, and the text is made readable on both.
/// The system's blur on macOS is taken as the same.
const DARK: (u32, u32) = (0x0c, 0x62);
const LIGHT: (u32, u32) = (0x9e, 0xff);
/// The ground's hue while the app wears no theme.
const NO_THEME: u32 = 0x8aa0b8;
/// The system gives the blur: the window is clear, and Skiff draws no ground.
const SYSTEM_BLUR: bool = cfg!(target_os = "macos");

const fn gray(v: u32) -> u32 {
    v * 0x010101
}

/// The ground at its worst for the text: the lightest of a dark app, the darkest of a light one.
fn worst(light: bool) -> u32 {
    gray(if light { LIGHT.0 } else { DARK.1 })
}

/// `glassSurfaces`: the surfaces that text stands on while the glass is on: a
/// panel, a row under the pointer on it, and a terminal's head.
pub fn surfaces(panel: u32, pane: u32, level: u8, light: bool) -> [u32; 3] {
    let part = f64::from(level) / 100.;
    let p = theme::mix(panel, worst(light), PANEL_CLEAR * part);
    [
        p,
        theme::mix(p, if light { 0 } else { 0xffffff }, 0.12),
        theme::mix(pane, worst(light), PANE_CLEAR * part),
    ]
}

/// `paneGlass`: a terminal's ground on the glass. First: how solid the pane
/// paints its color. Second: the color its text is measured on, the same
/// fill over the worst ground.
pub fn pane_glass(bg: u32, light: bool, level: u8) -> (f32, u32) {
    let odd = theme::is_light(bg) != light;
    let clear = if odd { ODD_CLEAR } else { PANE_CLEAR } * f64::from(level) / 100.;
    let under = if odd {
        gray(if light { LIGHT.1 } else { DARK.0 })
    } else {
        worst(light)
    };
    ((1. - clear) as f32, theme::mix(bg, under, clear))
}

/// The worn override and Glass setting. Picking an app theme invalidates this key.
type Key = (Option<String>, Option<u8>);

/// The project picture's field: asked for, no picture, or read.
enum Load {
    Wait,
    Failed,
    Got(ground::Field),
}

/// The glass of the moment and the ground under it.
#[derive(Default)]
pub struct Ground {
    /// The id of the theme the app wears. `None`: the app theme. `settle_theme` sets it.
    pub wear: Option<String>,
    /// The app theme itself. `None`: Harbor.
    app: Option<TerminalTheme>,
    /// Themes read so far, by id.
    found: HashMap<String, Option<TerminalTheme>>,
    // Tauri keeps the stylesheet palette until the applied theme or Glass changes.
    startup_palette: bool,
    settled: Option<Key>,
    level: u8,
    /// The startup palette or the worn theme's colors on the glass. `None`: its own colors hold.
    tokens: Option<Tokens>,
    /// The hue of the ground.
    main: u32,
    /// The project's picture, by file.
    field: Option<(PathBuf, Load)>,
    /// The picture on screen, and the file, hue and lightness it was drawn for.
    picture: Option<((Option<PathBuf>, u32, bool), Arc<RenderImage>)>,
    /// The window is clear (macOS).
    clear: bool,
    /// Counts the moves of the Glass control: only the last one is saved.
    moves: u64,
}

impl Ground {
    /// The glass for this app theme. `None`: Harbor.
    pub fn new(app: Option<&TerminalTheme>) -> Self {
        Self {
            app: app.cloned(),
            startup_palette: true,
            ..Default::default()
        }
    }

    pub fn app_id(&self) -> Option<&str> {
        self.app.as_ref().map(|t| t.id.as_str())
    }

    /// The person picked this app theme.
    pub fn set_app(&mut self, app: &TerminalTheme) {
        self.app = Some(app.clone());
        self.settled = None;
    }

    /// The Glass control moved to `level`: it shows at once. Returns the number of this move.
    pub fn moved(&mut self, level: u8) -> u64 {
        self.level = level;
        self.moves += 1;
        self.moves
    }

    /// The control stands still since move `turn`.
    pub fn still(&self, turn: u64) -> bool {
        self.moves == turn
    }
}

impl Workspace {
    /// The level of the glass, 0 (off) to 100.
    pub fn glass_level(&self) -> u8 {
        self.ground.level
    }

    /// A bar, a list or a page on the glass: `PANEL_CLEAR` of the ground shows at 100.
    pub fn panel(&self, color: u32) -> Hsla {
        match self.glass_level() {
            0 => rgb(color).into(),
            level => rgba_of(color, (1. - PANEL_CLEAR * f64::from(level) / 100.) as f32),
        }
    }

    /// `shownProject`: the focused session's project, else the selected one.
    fn shown_project(&self) -> Option<&skiff_core::project::Project> {
        let focused = self
            .active_index()
            .and_then(|i| self.session_place(&self.screens[i].info))
            .map(|place| place.project);
        self.projects
            .get(focused.or_else(|| self.current_project())?)
    }

    /// The shown project's background image and how opaque its panes are
    /// over it, in percent. The opacity dialog's value shows while it is open.
    fn project_picture(&self) -> Option<(PathBuf, u8)> {
        let p = self.shown_project()?;
        let file = PathBuf::from(p.background.as_ref()?);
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

    /// The picture behind the panes and how opaque they are over it. On the
    /// glass there is none: the picture is the ground of the whole app.
    pub fn backdrop(&self) -> Option<(PathBuf, u8)> {
        self.project_picture().filter(|_| self.glass_level() == 0)
    }

    /// A terminal's ground on the glass: the clearest surface.
    pub fn pane_fill(&self, color: u32) -> Hsla {
        // Over the project's image, the panes are as opaque as the project says.
        if let Some((_, percent)) = self.backdrop() {
            return rgba_of(color, f32::from(percent) / 100.);
        }
        match self.glass_level() {
            0 => rgb(color).into(),
            level => rgba_of(color, pane_glass(color, self.tokens.light, level).0),
        }
    }

    /// The color a terminal's text is measured on while the glass is on.
    pub fn pane_ground(&self, bg: u32) -> Option<u32> {
        match self.glass_level() {
            0 => None,
            level => Some(pane_glass(bg, self.tokens.light, level).1),
        }
    }

    /// A terminal's colors on the glass: body text at 7 to 1 on the pane's
    /// ground at least, the program's gray at 4.5.
    pub fn glass_term(&self, colors: &TermColors) -> TermColors {
        let mut out = colors.clone();
        if let Some(ground) = self.pane_ground(colors.bg) {
            out.fg = theme::readable(out.fg, &[ground], 7.);
            out.ansi[8] = theme::readable(out.ansi[8], &[ground], theme::GLASS_CONTRAST);
        }
        out
    }

    /// The fill of a pane's head. On the glass the terminal's ground shows
    /// behind it, and the waiting fill is a wash over that.
    pub fn head_fill(&self, waiting: bool, pane_bg: u32) -> Option<Hsla> {
        let t = self.tokens;
        match (self.glass_level() > 0, waiting) {
            (true, true) => Some(rgba_of(t.waiting, 0.13)),
            (true, false) => None,
            (false, true) => Some(rgb(t.waiting_bg).into()),
            (false, false) => Some(rgb(pane_bg).into()),
        }
    }

    /// Call on every frame, after `settle_theme`. The level and the colors
    /// follow the theme on screen, the window turns clear where the system
    /// blurs, and the ground is drawn again when its picture or theme changed.
    pub fn glass_settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Each frame settles the glass once: the count of frames is taken here.
        crate::perf::add(&crate::perf::FRAMES, 1);
        // With no saved pick, the app uses the same bundled default as its
        // terminals and the active card. Harbor is only the startup palette.
        if self.ground.app.is_none() {
            let default = theme::default_theme();
            self.app_tokens = theme::tokens(&default);
            self.ground.app = Some(default);
            if self.ground.wear.is_none() {
                self.tokens = self.app_tokens;
            }
        }
        let key: Key = (self.ground.wear.clone(), self.glass_set);
        if self.ground.settled.as_ref() != Some(&key) {
            let worn = match &key.0 {
                Some(id) => self
                    .ground
                    .found
                    .entry(id.clone())
                    .or_insert_with(|| theme::find(id))
                    .clone(),
                None => self.ground.app.clone(),
            };
            let level = self
                .glass_set
                .or(worn.as_ref().and_then(|t| t.glass))
                .unwrap_or(0)
                .min(100);
            self.ground.level = level;
            // `applyApp` first runs before `loadThemes`, with the default id
            // and Glass off. Only a change to that key replaces Harbor.
            self.ground.startup_palette &= level == 0
                && worn
                    .as_ref()
                    .is_some_and(|t| t.id == skiff_core::theme::DEFAULT_THEME);
            self.ground.tokens = if self.ground.startup_palette {
                Some(theme::HARBOR)
            } else {
                worn.as_ref()
                    .filter(|_| level > 0)
                    .map(|t| theme::tokens_on(t, level))
            };
            self.ground.main = worn
                .as_ref()
                .and_then(|t| theme::hex(&theme::signature(t)))
                .unwrap_or(NO_THEME);
            self.ground.settled = Some(key);
        }
        if let Some(tokens) = self.ground.tokens {
            self.tokens = tokens;
        }
        // A theme can change the level in this frame.
        self.sync_glass_slider(window, cx);
        let on = self.ground.level > 0;
        if SYSTEM_BLUR {
            // The window changes only when the glass goes on or off: each change builds its pipelines again.
            if on != self.ground.clear {
                self.ground.clear = on;
                window.set_background_appearance(if on {
                    WindowBackgroundAppearance::Blurred
                } else {
                    WindowBackgroundAppearance::Opaque
                });
            }
            return;
        }
        if !on {
            if let Some((_, old)) = self.ground.picture.take() {
                cx.drop_image(old, Some(window));
            }
            return;
        }
        let file = self.project_picture().map(|(file, _)| file);
        if let Some(file) = &file
            && self.ground.field.as_ref().is_none_or(|(f, _)| f != file)
        {
            self.ground.field = Some((file.clone(), Load::Wait));
            let (read, asked) = (file.clone(), file.clone());
            self.bg(
                cx,
                move || ground::picture(&read),
                move |this, field, _| {
                    if let Some((f, load)) = this.ground.field.as_mut()
                        && *f == asked
                    {
                        *load = field.map_or(Load::Failed, Load::Got);
                    }
                },
            );
        }
        let light = self.tokens.light;
        let main = self.ground.main;
        let load = file
            .as_ref()
            .and_then(|_| self.ground.field.as_ref().map(|(_, load)| load));
        // The picture on screen stays until the project's own is read.
        if matches!(load, Some(Load::Wait)) && self.ground.picture.is_some() {
            return;
        }
        let field = match load {
            Some(Load::Got(field)) => Some(field),
            _ => None,
        };
        let drawn = (file.filter(|_| field.is_some()), main, light);
        if self
            .ground
            .picture
            .as_ref()
            .is_none_or(|(d, _)| *d != drawn)
        {
            let image = match field {
                Some(field) => ground::paint(field, main, light),
                None => ground::paint(&ground::soft_light(), main, light),
            };
            if let Some((_, old)) = self.ground.picture.replace((drawn, image)) {
                cx.drop_image(old, Some(window));
            }
        }
    }

    /// The picture under the whole app while the glass is on.
    pub fn ground_el(&self) -> Option<AnyElement> {
        if self.glass_level() == 0 || SYSTEM_BLUR {
            return None;
        }
        let image = self.ground.picture.as_ref()?.1.clone();
        Some(
            img(image)
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
        )
    }
}
