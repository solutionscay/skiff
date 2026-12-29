//! Settings › Appearance, as the appearance page of `appearance/settings.ts`
//! and `appearance/themeCards.ts` draw it: the Avatar finish row with its
//! sample faces, then the app theme as a grid of cards with a filter.
use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use gpui::{
    AnyElement, Context, FontWeight, Image, ImageFormat, InteractiveElement, IntoElement,
    ParentElement, PathPromptOptions, SharedString, Styled, Window, base::Button, div, img,
    prelude::FluentBuilder, px, rgb,
};
use skiff_core::theme::{ColorFamily, DEFAULT_THEME, TerminalTheme};

use super::{
    kit::Col,
    stops::{At, Kind, Run},
};
use crate::{
    Workspace,
    face::{self, Finish},
    inputs::Look,
    store,
    theme::{self, hex, mix},
};

/// The key of the search field, and of the Avatar finish picker.
const SEARCH: &str = "set.appearance.search";
const FINISH: &str = "set.appearance.finish";
/// Where the finish is kept, as the desktop app's local storage names it.
const FINISH_KEY: &str = "skiff.avatarFinish";

/// The Avatar finish row: the label, the picker, the sample faces.
const FINISH_COLS: [Col; 3] = [Col::W(200.), Col::W(200.), Col::Grow];
/// The width of the Settings page list at the left of the page.
const NAV_WIDTH: f32 = 284.;
/// The least width of a theme card.
const CARD_MIN: f32 = 240.;
/// The side of a sample face.
const SAMPLE_PX: f32 = 28.;

/// The color families in the order of their swatches, each with its swatch color.
const FAMILIES: [(&str, u32); 11] = [
    ("Neutral", 0x8a8f98),
    ("Beige", 0xe4d2ac),
    ("Red", 0xe5484d),
    ("Orange", 0xf07630),
    ("Yellow", 0xe8c547),
    ("Green", 0x46a758),
    ("Cyan", 0x2fb7c4),
    ("Blue", 0x3e7bfa),
    ("Purple", 0x8e5cf6),
    ("Pink", 0xe45fa8),
    ("Unclassified", 0x8a8f98),
];
const MODES: [&str; 3] = ["Dark", "Soft", "Light"];
const FINISHES: [(&str, &str); 3] = [("plush", "Plush"), ("gummy", "Gummy"), ("flat", "Flat")];

/// The icons of the two tools, as `themeCards.ts` draws them.
const ICON_IMPORT: &str = r#"<path d="M12 4v11M7 10l5 5 5-5M5 20h14"></path>"#;
const ICON_FOLDER: &str = r#"<path d="M3 6h6l2 2h10v11H3z"></path>"#;

/// One theme card: what the filter reads and the colors of its preview.
struct Card {
    id: String,
    name: String,
    family: &'static str,
    mode: &'static str,
    /// The name and the color family in lower case, for the search.
    text: String,
    signature: u32,
    bg: u32,
    side: u32,
    side_rule: u32,
    bar: u32,
    fg: u32,
    warn: u32,
    dim: u32,
    err: u32,
    cursor: u32,
}

/// What the page keeps while Settings is open.
#[derive(Default)]
pub struct State {
    themes: Vec<TerminalTheme>,
    cards: Vec<Card>,
    /// The id of the app theme.
    active: Option<String>,
    /// The color family and the brightness the grid shows. `None`: all.
    family: Option<&'static str>,
    mode: Option<&'static str>,
    /// The stored avatar finish.
    finish: String,
    /// One seed for each sample face.
    seeds: Vec<u32>,
    /// The words in place of the count: the errors of an import.
    status: Option<String>,
    error: Option<String>,
}

/// What a read gives: the themes, this client's app theme or the fault of
/// its read, the person's own app theme, and the stored avatar finish.
type Loaded = (
    Vec<TerminalTheme>,
    Result<Option<String>, String>,
    Option<String>,
    String,
);

fn linear(c: u32) -> [f64; 3] {
    [c >> 16 & 255, c >> 8 & 255, c & 255].map(|v| {
        let c = f64::from(v) / 255.;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    })
}

fn luminance(c: u32) -> f64 {
    let [r, g, b] = linear(c);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn contrast(a: u32, b: u32) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

fn is_light(bg: u32) -> bool {
    contrast(0, bg) > contrast(0xffffff, bg)
}

/// `readable` of colors.ts, on one ground.
fn readable(c: u32, on: u32, ratio: f64) -> u32 {
    let end = if is_light(on) { 0 } else { 0xffffff };
    (0..=100)
        .map(|i| mix(c, end, f64::from(i) / 100.))
        .find(|&candidate| contrast(candidate, on) >= ratio)
        .unwrap_or(end)
}

/// The L of OKLab.
fn oklab_lightness(c: u32) -> f64 {
    let [r, g, b] = linear(c);
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s
}

fn family_of(t: &TerminalTheme) -> &'static str {
    match &t.color_family {
        Some(ColorFamily::Neutral) => "Neutral",
        Some(ColorFamily::Beige) => "Beige",
        Some(ColorFamily::Red) => "Red",
        Some(ColorFamily::Orange) => "Orange",
        Some(ColorFamily::Yellow) => "Yellow",
        Some(ColorFamily::Green) => "Green",
        Some(ColorFamily::Cyan) => "Cyan",
        Some(ColorFamily::Blue) => "Blue",
        Some(ColorFamily::Purple) => "Purple",
        Some(ColorFamily::Pink) => "Pink",
        None => "Unclassified",
    }
}

/// `themeProfile` and `previewColors` of the desktop app, for one theme.
fn card_of(t: &TerminalTheme) -> Card {
    let bg = hex(&t.background).unwrap_or(0x0f1216);
    let ground = hex(&t.foreground).unwrap_or(0xe6e8eb);
    let light = is_light(bg);
    let ink = |c: u32| if light { readable(c, bg, 7.) } else { c };
    let ansi = |i: usize| t.palette.get(i).and_then(|s| hex(s)).unwrap_or(ground);
    let fg = ink(ground);
    let family = family_of(t);
    let mode = if light {
        "Light"
    } else if oklab_lightness(bg) >= 0.25 {
        "Soft"
    } else {
        "Dark"
    };
    Card {
        id: t.id.clone(),
        name: t.name.clone(),
        family,
        mode,
        text: format!("{} {family}", t.name).to_lowercase(),
        signature: t.main_color.as_deref().and_then(hex).unwrap_or(ground),
        bg,
        side: mix(bg, ground, 0.06),
        side_rule: mix(bg, ground, 0.16),
        bar: mix(bg, ground, 0.35),
        fg,
        warn: ink(ansi(3)),
        dim: readable(mix(fg, bg, 0.3), bg, 4.5),
        err: ink(ansi(1)),
        cursor: t.cursor.as_deref().and_then(hex).unwrap_or(ground),
    }
}

/// Random seeds for the sample faces.
fn new_seeds() -> Vec<u32> {
    let mut x = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(1, |d| d.subsec_nanos() ^ d.as_secs() as u32)
        | 1;
    (0..64)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            1 + x % 0xff_ffff
        })
        .collect()
}

/// `shuffled`: the avatar swatches in an order that `seed` picks.
fn shuffled(seed: u32) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = face::AVATAR_SWATCHES.to_vec();
    let mut x = if seed == 0 { 1 } else { seed };
    for i in (1..out.len()).rev() {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        out.swap(i, x as usize % (i + 1));
    }
    out
}

/// A face's SVG as GPUI 0.2 needs it, as `for_gpui` of side.rs makes it: the
/// picture at four times its size, the noise scaled with it, and red and
/// blue swapped.
fn face_for_gpui(svg: &str, size: f32) -> String {
    const NOISE: f32 = 4.;
    let side = (size * 4.).round();
    let svg = svg.replacen(
        "width=\"64\" height=\"64\"",
        &format!("width=\"{side}\" height=\"{side}\""),
        1,
    );
    let mut out = String::with_capacity(svg.len() + 256);
    let mut rest = svg.as_str();
    const KEY: &str = "baseFrequency=\"";
    while let Some(at) = rest.find(KEY) {
        let (head, tail) = rest.split_at(at + KEY.len());
        out.push_str(head);
        let end = tail.find('"').unwrap_or(0);
        let scaled: Vec<String> = tail[..end]
            .split_whitespace()
            .map(|n| {
                n.parse::<f32>()
                    .map_or(n.to_owned(), |v| (v * NOISE).to_string())
            })
            .collect();
        out.push_str(&scaled.join(" "));
        rest = &tail[end..];
    }
    out.push_str(rest);
    let Some(open) = out.find('>').map(|i| i + 1) else {
        return out;
    };
    let Some(close) = out.rfind("</svg>") else {
        return out;
    };
    let swap = "<filter id=\"gpui-swap\" filterUnits=\"userSpaceOnUse\" x=\"-16\" y=\"-16\" width=\"64\" height=\"64\" color-interpolation-filters=\"sRGB\"><feColorMatrix type=\"matrix\" values=\"0 0 1 0 0 0 1 0 0 0 1 0 0 0 0 0 0 0 1 0\"/></filter><g filter=\"url(#gpui-swap)\">";
    out.insert_str(close, "</g>");
    out.insert_str(open, swap);
    out
}

impl Workspace {
    fn look_state(&self) -> Option<&State> {
        self.settings.as_ref().map(|s| &s.appearance)
    }

    /// The page reads its data. `shown`: it is the page on screen.
    pub fn open_appearance(&mut self, _shown: bool, cx: &mut Context<Self>) {
        if self.settings.is_none() {
            return;
        }
        // The search keeps its words while Settings is open.
        if !self.inputs.contains_key(SEARCH) {
            self.input_set(SEARCH, "", false);
        }
        if let Some(s) = self.settings.as_mut()
            && s.appearance.seeds.is_empty()
        {
            s.appearance.seeds = new_seeds();
        }
        self.look_load(cx);
    }

    /// Reads the themes, the app theme and the avatar finish.
    fn look_load(&mut self, cx: &mut Context<Self>) {
        let live = self.live();
        self.bg(
            cx,
            move || {
                let themes = skiff_core::theme::list();
                // The setting this client writes.
                let own = skiff_core::config::client::load()
                    .map(|c| c.appearance.theme)
                    .map_err(|e| format!("{e:#}"));
                // The person's own setting: the app wears it until this client has one.
                let theirs = if live {
                    None
                } else {
                    theme::app_theme(Some(
                        skiff_core::state::real_config_path().with_file_name("client.toml"),
                    ))
                    .map(|t| t.id)
                };
                let finish = store::get(FINISH_KEY).unwrap_or_default();
                (themes, own, theirs, finish)
            },
            |this, (themes, own, theirs, finish): Loaded, _| {
                let Some(s) = this.settings.as_mut() else {
                    return;
                };
                let a = &mut s.appearance;
                let set = match own {
                    Ok(id) => id.or(theirs),
                    Err(e) => {
                        a.error = Some(e);
                        theirs
                    }
                };
                a.active = Some(
                    set.filter(|id| themes.iter().any(|t| t.id == *id))
                        .unwrap_or_else(|| DEFAULT_THEME.to_owned()),
                );
                a.cards = themes.iter().map(card_of).collect();
                a.themes = themes;
                if let Some(f) = a.family
                    && !a.cards.iter().any(|c| c.family == f)
                {
                    a.family = None;
                }
                a.finish = finish;
            },
        );
    }

    /// A click on a card: the app wears the theme at once, then the setting is saved.
    fn look_pick_theme(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.live() {
            return;
        }
        let Some(picked) = self
            .look_state()
            .and_then(|a| a.themes.iter().find(|t| t.id == id))
            .cloned()
        else {
            return;
        };
        self.app_tokens = theme::tokens(&picked);
        self.app_term = theme::term_colors(&picked);
        self.app_signature = theme::signature(&picked);
        self.ground.set_app(&picked);
        self.settle_theme();
        if let Some(s) = self.settings.as_mut() {
            s.appearance.active = Some(picked.id.clone());
            s.appearance.error = None;
            s.appearance.status = None;
        }
        let id = picked.id;
        self.bg(
            cx,
            move || {
                skiff_core::config::set_app_theme(Some(id.as_str())).map_err(|e| format!("{e:#}"))
            },
            |this, saved: Result<(), String>, _| {
                if let (Err(e), Some(s)) = (saved, this.settings.as_mut()) {
                    s.appearance.error = Some(e);
                }
            },
        );
    }

    /// Import themes…: the files come from the system's file picker.
    fn look_import_themes(&mut self, cx: &mut Context<Self>) {
        if self.live() {
            return;
        }
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Import theme files".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(picked))) = paths.await else {
                return;
            };
            if picked.is_empty() {
                return;
            }
            let _ = this.update(cx, |view, cx| {
                view.bg(
                    cx,
                    move || skiff_core::theme::import_files(&picked),
                    |this, errors: Vec<String>, cx| {
                        if let Some(s) = this.settings.as_mut() {
                            s.appearance.status = (!errors.is_empty()).then(|| errors.join("; "));
                        }
                        this.look_load(cx);
                    },
                );
                cx.notify();
            });
        })
        .detach();
    }

    /// Open theme folder: the folder opens in the system's file manager.
    fn look_open_folder(&mut self, cx: &mut Context<Self>) {
        if self.live() {
            return;
        }
        self.bg(
            cx,
            || -> Result<(), String> {
                let path = skiff_core::theme::theme_dir()
                    .ok_or_else(|| "Cannot find the theme folder".to_owned())?;
                std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
                skiff_core::open::open_default(&path).map_err(|e| format!("{e:#}"))
            },
            |this, opened: Result<(), String>, _| {
                if let (Err(e), Some(s)) = (opened, this.settings.as_mut()) {
                    s.appearance.status = Some(e);
                }
            },
        );
    }

    /// The search gave up the keys: the grid shows its words already.
    pub fn commit_appearance(&mut self, _key: &str, _text: &str, _cx: &mut Context<Self>) {}

    /// A pick in the Avatar finish picker.
    pub fn pick_appearance(&mut self, key: &str, value: &str, cx: &mut Context<Self>) {
        if self.look_pick(key, value, cx) || key != FINISH {
            return;
        }
        let finish = Finish::parse(value).as_str().to_owned();
        if let Some(s) = self.settings.as_mut() {
            s.appearance.finish = finish.clone();
        }
        // Every face in the window takes the finish at once.
        self.avatar_finish = Finish::parse(value);
        self.faces.borrow_mut().clear();
        // The client's own file: no setting of the person.
        self.bg(
            cx,
            move || store::set(FINISH_KEY, Some(finish.as_str())),
            |_, (), _| {},
        );
    }

    /// The search changed: the count shows again in place of other words.
    pub fn typed_appearance(&mut self, key: &str, _cx: &mut Context<Self>) {
        if key == SEARCH
            && let Some(s) = self.settings.as_mut()
        {
            s.appearance.status = None;
        }
    }

    /// The count on the page's tab: none.
    pub fn count_appearance(&self) -> String {
        String::new()
    }

    /// A face of the sample strip, from the faces drawn so far.
    fn look_sample_face(&self, key: String, svg: impl FnOnce() -> String) -> AnyElement {
        let size = SAMPLE_PX;
        let image = self
            .faces
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| {
                Arc::new(Image::from_bytes(
                    ImageFormat::Svg,
                    face_for_gpui(&svg(), size).into_bytes(),
                ))
            })
            .clone();
        let scale = face::VIEW_SIDE / face::FACE_SIDE;
        let margin = size * face::VIEW_MARGIN / face::FACE_SIDE;
        div()
            .size(px(size))
            .flex_none()
            .relative()
            .child(
                img(image)
                    .absolute()
                    .left(px(-margin))
                    .top(px(-margin))
                    .size(px(size * scale)),
            )
            .into_any_element()
    }

    /// The Avatar finish row: the picker, then the Admiral and crew faces in the finish.
    fn look_finish_row(&self, a: &State, width: f32, cx: &Context<Self>) -> AnyElement {
        let finish = Finish::parse(&a.finish);
        let label = div()
            .px(px(12.))
            .truncate()
            .font_weight(FontWeight::MEDIUM)
            .child("Avatar finish")
            .into_any_element();
        let shown = FINISHES
            .iter()
            .find(|f| f.0 == finish.as_str())
            .map_or("Plush", |f| f.1);
        let picker = self.set_picker(
            FINISH,
            "Avatar finish",
            shown,
            false,
            FINISHES
                .iter()
                .map(|(value, label)| ((*value).to_owned(), (*label).to_owned()))
                .collect(),
            finish.as_str(),
            cx,
        );
        // As many faces as fit the strip, on one line.
        let (gap, pad) = (8., 12.);
        let room = width - 400. - 2. * pad;
        let crew = (((room + gap) / (SAMPLE_PX + gap)).floor() as usize)
            .saturating_sub(1)
            .min(a.seeds.len());
        let choice = self.avatars.get("");
        let color = face::avatar_color(
            "Admiral",
            choice.and_then(|c| c.1.as_deref()),
            Some(self.app_signature.as_str()),
        );
        let seed = choice.map(|c| c.0);
        let mut faces = vec![self.look_sample_face(
            format!("set.appearance\0admiral\0{}\0{color}", finish.as_str()),
            || face::admiral_svg(seed, &color, finish),
        )];
        let order = shuffled(a.seeds.first().copied().unwrap_or(1));
        for (i, seed) in a.seeds.iter().take(crew).enumerate() {
            let color = order[i % order.len()];
            faces.push(self.look_sample_face(
                format!("set.appearance\0{seed}\0{}\0{color}", finish.as_str()),
                || face::skipper_svg("", Some(*seed), color, finish),
            ));
        }
        let strip = div()
            .size_full()
            .flex()
            .items_center()
            .gap(px(gap))
            .px(px(pad))
            .overflow_hidden()
            .children(faces)
            .into_any_element();
        self.set_row(&FINISH_COLS, vec![label, picker, strip])
            .into_any_element()
    }

    /// A quiet word button of the filter: Dark, Soft, Light and All. A press runs `run`.
    #[allow(clippy::too_many_arguments)]
    fn look_filter_word(
        &self,
        id: &str,
        word: &str,
        on: bool,
        pad: f32,
        height: f32,
        run: Run,
        cx: &Context<Self>,
    ) -> Button {
        let t = self.tokens;
        let group = SharedString::from(format!("tc-word:{id}:hover"));
        self.stop_btn(format!("tc-word:{id}"), Some(run), (0., 6.), cx)
            .selected(on)
            .group(group.clone())
            .h_full()
            .flex_none()
            .px(px(2.))
            .child(
                div()
                    .h(px(height))
                    .flex()
                    .items_center()
                    .px(px(pad))
                    .rounded(px(6.))
                    .text_size(px(12.))
                    .whitespace_nowrap()
                    .text_color(rgb(if on { t.text } else { t.text_3 }))
                    .when(on, |d| d.bg(t.btn_fill()))
                    .group_hover(group, |s| s.bg(t.btn_fill()).text_color(rgb(t.text)))
                    .child(word.to_owned()),
            )
    }

    /// An icon button of the filter, a row wide. `name`: what it does. A press runs `run`.
    fn look_filter_tool(
        &self,
        id: &'static str,
        name: &'static str,
        paths: &str,
        run: Run,
        cx: &Context<Self>,
    ) -> Button {
        let t = self.tokens;
        // GPUI reads an SVG picture's red and blue the other way round.
        let c = t.text_3;
        let ink = (c & 0xff) << 16 | (c & 0xff00) | (c >> 16 & 0xff);
        let image = self
            .faces
            .borrow_mut()
            .entry(format!("set.appearance\0{id}\0{ink}"))
            .or_insert_with(|| {
                let svg = format!(
                    r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 24 24" fill="none" stroke="#{ink:06x}" stroke-width="2" stroke-linecap="square">{paths}</svg>"##
                );
                Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()))
            })
            .clone();
        let group = SharedString::from(format!("{id}:hover"));
        self.stop_btn(id, Some(run), (0., 6.), cx)
            .accessibility_label(name)
            .group(group.clone())
            .w(px(40.))
            .h_full()
            .flex_none()
            .child(
                div()
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .group_hover(group, |s| s.bg(t.btn_fill()))
                    .child(img(image).size(px(16.))),
            )
    }

    /// `.tc-tools` in Settings: the search, the brightness words, the color
    /// swatches, the two tools and the count, in one row.
    fn look_filter_row(
        &self,
        a: &State,
        shown: usize,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let look = Look {
            mono: false,
            size: 13.,
            medium: false,
        };
        let focused = self.input_focused(SEARCH);
        let search = div().flex_1().min_w_0().h_full().p(px(4.)).child(
            div()
                .size_full()
                .flex()
                .items_center()
                .px(px(8.))
                .rounded(px(6.))
                .relative()
                .child(self.stop(SEARCH, Kind::Field, 0., 6., cx))
                .when(focused, |d| {
                    d.border_1().border_color(rgb(t.text_3)).px(px(7.))
                })
                .child(self.input_el(SEARCH, look, t.text, "Find by name or color", window, cx)),
        );
        // A second click on the pressed word clears the filter.
        let mut modes = Vec::new();
        for mode in MODES {
            let on = a.mode == Some(mode);
            modes.push(self.look_filter_word(
                mode,
                mode,
                on,
                8.,
                28.,
                Self::press(cx, move |this, _, _, cx| {
                    if let Some(s) = this.settings.as_mut() {
                        let a = &mut s.appearance;
                        a.mode = if a.mode == Some(mode) {
                            None
                        } else {
                            Some(mode)
                        };
                        a.status = None;
                    }
                    cx.notify();
                }),
                cx,
            ));
        }
        // One swatch for each color family in the list. All clears the filter.
        let mut swatches = vec![
            self.look_filter_word(
                "all",
                "All",
                a.family.is_none(),
                4.,
                20.,
                Self::press(cx, |this, _, _, cx| {
                    if let Some(s) = this.settings.as_mut() {
                        s.appearance.family = None;
                        s.appearance.status = None;
                    }
                    cx.notify();
                }),
                cx,
            )
            .into_any_element(),
        ];
        for (family, color) in FAMILIES {
            if !a.cards.iter().any(|c| c.family == family) {
                continue;
            }
            let on = a.family == Some(family);
            swatches.push(
                self.stop_btn(
                    format!("tc-swatch:{family}"),
                    Some(Self::press(cx, move |this, _, _, cx| {
                        if let Some(s) = this.settings.as_mut() {
                            s.appearance.family = Some(family);
                            s.appearance.status = None;
                        }
                        cx.notify();
                    })),
                    (-2., 6.),
                    cx,
                )
                .accessibility_label(family)
                .selected(on)
                .size(px(20.))
                .flex_none()
                .rounded(px(4.))
                .bg(rgb(color))
                .border_1()
                .border_color(rgb(if on { t.text } else { color }))
                .when(!on, |d| d.hover(|s| s.border_color(rgb(t.text_3))))
                // Selected: a ring inside the swatch.
                .when(on, |d| {
                    d.child(
                        div()
                            .size_full()
                            .rounded(px(3.))
                            .border_2()
                            .border_color(rgb(t.bg_panel)),
                    )
                })
                .into_any_element(),
            );
        }
        let mut tools = Vec::new();
        if !self.live() {
            tools.push(self.look_filter_tool(
                "tc-import",
                "Import themes",
                ICON_IMPORT,
                Self::press(cx, |this, _, _, cx| {
                    this.look_import_themes(cx);
                    cx.notify();
                }),
                cx,
            ));
            tools.push(self.look_filter_tool(
                "tc-folder",
                "Open the themes folder",
                ICON_FOLDER,
                Self::press(cx, |this, _, _, cx| {
                    this.look_open_folder(cx);
                    cx.notify();
                }),
                cx,
            ));
        }
        let total = a.cards.len();
        let status = a.status.clone().unwrap_or_else(|| {
            format!(
                "{shown} of {total} theme{}",
                if total == 1 { "" } else { "s" }
            )
        });
        div()
            .h(px(40.))
            .flex_none()
            .flex()
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(search)
            .child(
                div()
                    .h_full()
                    .flex_none()
                    .flex()
                    .border_l_1()
                    .border_color(rgb(t.rule))
                    .children(modes),
            )
            .child(
                div()
                    .h_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(10.))
                    .border_l_1()
                    .border_r_1()
                    .border_color(rgb(t.rule))
                    .children(swatches),
            )
            .children(tools)
            .child(
                div()
                    .h_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(px(12.))
                    .border_l_1()
                    .border_color(rgb(t.rule))
                    .text_size(px(12.))
                    .text_color(rgb(t.text_3))
                    .whitespace_nowrap()
                    .child(status),
            )
            .into_any_element()
    }

    /// `.tc-card` in Settings: a small Skiff window in the theme's colors
    /// over a foot with the theme's signature, name and color family.
    fn look_theme_card(&self, c: &Card, on: bool, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let line =
            |parts: Vec<(&'static str, u32)>| {
                div()
                    .h(px(13.5))
                    .flex_none()
                    .flex()
                    .overflow_hidden()
                    .children(parts.into_iter().map(|(words, color)| {
                        div().flex_none().text_color(rgb(color)).child(words)
                    }))
            };
        let preview = div()
            .h(px(119.))
            .flex_none()
            .flex()
            .overflow_hidden()
            .bg(rgb(c.bg))
            .child(
                div()
                    .w(px(36.))
                    .h_full()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .px(px(6.))
                    .py(px(10.))
                    .bg(rgb(c.side))
                    .border_r_1()
                    .border_color(rgb(c.side_rule))
                    .children([0.7, 0.5, 0.6].map(|share: f32| {
                        div()
                            .h(px(4.))
                            .flex_none()
                            .w(px(23. * share))
                            .bg(rgb(c.bar))
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .px(px(10.))
                    .py(px(9.))
                    .overflow_hidden()
                    .font_family("JetBrains Mono")
                    .text_size(px(10.))
                    .line_height(px(13.5))
                    .whitespace_nowrap()
                    .child(line(vec![("~/skiff main $ cargo test", c.fg)]))
                    .child(line(vec![("Compiling skiffd", c.fg)]))
                    .child(line(vec![("warning", c.warn), (": unused var", c.dim)]))
                    .child(line(vec![("error", c.err), ("[E0308] types", c.fg)]))
                    .child(
                        div()
                            .h(px(13.5))
                            .flex_none()
                            .flex()
                            .items_center()
                            .child(div().flex_none().text_color(rgb(c.fg)).child("$"))
                            .child(
                                div()
                                    .ml(px(6.))
                                    .w(px(6.))
                                    .h(px(11.))
                                    .flex_none()
                                    .bg(rgb(c.cursor)),
                            ),
                    ),
            );
        let foot = div()
            .h(px(40.))
            .flex_none()
            .relative()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .border_t_1()
            .border_color(rgb(t.rule))
            // The app theme: the selection fill and its bar.
            .when(on, |d| {
                d.bg(rgb(mix(t.item, t.text, if t.light { 0.1 } else { 0.12 })))
                    .child(
                        div()
                            .absolute()
                            .left(px(0.))
                            .top(px(0.))
                            .w(px(2.))
                            .h_full()
                            .bg(rgb(t.sel_bar)),
                    )
            })
            .child(
                div()
                    .size(px(10.))
                    .flex_none()
                    .rounded(px(2.))
                    .bg(rgb(c.signature)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .when(on, |d| d.text_color(rgb(t.text)))
                    .child(c.name.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .px(px(6.))
                    .py(px(1.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(t.rule_strong))
                    .text_size(px(10.))
                    .text_color(rgb(t.text_3))
                    .child(c.family),
            )
            .when(on, |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(t.text_2))
                        .child("✓ Active"),
                )
            });
        let id = c.id.clone();
        // `.tc-card`: a card is a button. A press makes its theme the app's.
        let run = (!self.live()).then(|| {
            Self::press(cx, move |this, _, _, cx| {
                this.look_pick_theme(&id, cx);
                cx.notify();
            })
        });
        // The card's picture is solid: its ring is drawn over it.
        let card = format!("tc-card:{}", c.id);
        let ring = self.stop_ringed(&At::Stop(card.clone()));
        self.stop_btn(card, run, (0., 0.), cx)
            .accessibility_label(c.name.clone())
            .selected(on)
            .flex_1()
            .min_w_0()
            .border_r_1()
            .border_b_1()
            .border_color(rgb(t.rule))
            .text_color(rgb(t.text_2))
            .hover(|s| s.text_color(rgb(t.text)))
            .child(
                div()
                    .w_full()
                    .relative()
                    .flex()
                    .flex_col()
                    .child(preview)
                    .child(foot)
                    .when(ring, |d| {
                        d.child(
                            div()
                                .absolute()
                                .inset_0()
                                .border_1()
                                .border_color(rgb(t.text_3)),
                        )
                    }),
            )
            .into_any_element()
    }

    /// The page: its head, the Avatar finish row, then the app theme's filter and cards.
    pub fn page_appearance(&self, window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut rows = vec![self.set_head("Appearance", Vec::new(), cx)];
        let Some(a) = self.look_state() else {
            return rows;
        };
        let width = (f32::from(window.viewport_size().width) - NAV_WIDTH).max(CARD_MIN);
        rows.extend(self.look_rows(cx));
        rows.push(self.look_finish_row(a, width, cx));
        if let Some(e) = a.error.as_deref() {
            rows.push(self.set_error(e));
        }
        rows.push(self.look_theme_band(cx));
        rows.push(self.look_glass(cx));
        // A color matches by its name; every word of the search must match.
        let query = self.input_text(SEARCH).to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        let shown: Vec<&Card> = a
            .cards
            .iter()
            .filter(|c| {
                words.iter().all(|w| c.text.contains(*w))
                    && a.family.is_none_or(|f| f == c.family)
                    && a.mode.is_none_or(|m| m == c.mode)
            })
            .collect();
        rows.push(self.look_filter_row(a, shown.len(), window, cx));
        // As many columns as cards of the least width fit.
        let cols = ((width / CARD_MIN).floor() as usize).max(1);
        for line in shown.chunks(cols) {
            let mut cells: Vec<AnyElement> = line
                .iter()
                .map(|c| self.look_theme_card(c, a.active.as_deref() == Some(c.id.as_str()), cx))
                .collect();
            // A short last line keeps the width of its cards.
            for _ in line.len()..cols {
                cells.push(div().flex_1().min_w_0().into_any_element());
            }
            rows.push(div().flex_none().flex().children(cells).into_any_element());
        }
        rows
    }
}
