//! Theme cards, as `appearance/themeCards.ts` and `styles/theme-cards.css`
//! draw them: a small Skiff window in the theme's colors over a foot with
//! the theme's signature, name and color family. Settings › Appearance and
//! the theme dialog of a project, a group and a session show the same cards
//! and the same filter controls.
use std::{path::PathBuf, sync::Arc};

use gpui::{
    BoxShadow, Context, Div, FontWeight, Image, ImageFormat, InteractiveElement, ParentElement,
    PathPromptOptions, SharedString, Styled,
    base::{Button, Radio},
    div, img, point,
    prelude::FluentBuilder,
    px, rgb,
};
use skiff_core::theme::{ColorFamily, TerminalTheme};

use crate::i18n::{tn, tr};
use crate::{
    Workspace,
    theme::{BODY_SIZE, CONTROL_RADIUS, LABEL_SIZE, SMALL_RADIUS, Tokens, hex, mix},
};

/// The least width of a theme card.
pub const CARD_MIN: f32 = 240.;

/// The color families in the order of their swatches, each with its swatch color.
pub const FAMILIES: [(&str, u32); 11] = [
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
pub const MODES: [&str; 3] = ["Dark", "Soft", "Light"];

/// The icons of the two tools, as `themeCards.ts` draws them.
pub const ICON_IMPORT: &str = r#"<path d="M12 4v11M7 10l5 5 5-5M5 20h14"></path>"#;
pub const ICON_FOLDER: &str = r#"<path d="M3 6h6l2 2h10v11H3z"></path>"#;

/// One theme card: what the filter reads and the colors of its preview.
pub struct Card {
    pub id: String,
    pub name: String,
    pub family: &'static str,
    pub mode: &'static str,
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

impl Card {
    /// The filter shows the card: every word of the search is in its name
    /// or color, and its color family and brightness are the chosen ones.
    pub fn shows(&self, words: &[&str], family: Option<&str>, mode: Option<&str>) -> bool {
        words.iter().all(|w| self.text.contains(*w))
            && family.is_none_or(|f| f == self.family)
            && mode.is_none_or(|m| m == self.mode)
    }
}

/// Where a card stands.
#[derive(Clone, Copy, PartialEq)]
pub enum Place {
    /// `.set-cards`: flush in the Settings grid, split by 1px rules.
    Settings,
    /// `.tc-panel`: a framed card of the theme dialog. `ring`: it has the
    /// keys after keyboard use.
    Dialog { ring: bool },
}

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

pub fn family_name(family: &str) -> &'static str {
    match family {
        "Neutral" => tr("family.Neutral"),
        "Beige" => tr("family.Beige"),
        "Red" => tr("family.Red"),
        "Orange" => tr("family.Orange"),
        "Yellow" => tr("family.Yellow"),
        "Green" => tr("family.Green"),
        "Cyan" => tr("family.Cyan"),
        "Blue" => tr("family.Blue"),
        "Purple" => tr("family.Purple"),
        "Pink" => tr("family.Pink"),
        _ => tr("family.Unclassified"),
    }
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
pub fn card_of(t: &TerminalTheme) -> Card {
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
        text: format!("{} {family} {}", t.name, family_name(family)).to_lowercase(),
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

/// `theme.count`: how many cards the filter shows.
pub fn count_words(shown: usize, total: usize) -> String {
    tn("theme.count", total, &[("n", &shown.to_string())])
}

/// `.tc-preview`: a sidebar and a few terminal lines in the theme's colors.
fn preview(c: &Card, height: f32) -> Div {
    let line = |parts: Vec<(&'static str, u32)>| {
        div()
            .h(px(13.5))
            .flex_none()
            .flex()
            .overflow_hidden()
            .children(
                parts
                    .into_iter()
                    .map(|(words, color)| div().flex_none().text_color(rgb(color)).child(words)),
            )
    };
    div()
        .h(px(height))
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
        )
}

/// `--sel`: the fill of the active card's foot.
fn sel_fill(t: Tokens) -> u32 {
    mix(t.item, t.text, if t.light { 0.1 } else { 0.12 })
}

/// The inside of a `.tc-card`: the preview over the foot. `label` and
/// `badge` are the card's name and the word in its box. `on`: the card is
/// the active one.
pub fn card_face(c: &Card, label: &str, badge: &str, on: bool, place: Place, t: Tokens) -> Div {
    let dialog = matches!(place, Place::Dialog { .. });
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
        // The active card: the selection fill and its bar.
        .when(on, |d| {
            d.bg(rgb(sel_fill(t))).child(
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
                .text_size(px(BODY_SIZE))
                .when(on, |d| d.text_color(rgb(t.text)))
                .child(label.to_owned()),
        )
        .child(
            div()
                .flex_none()
                .px(px(6.))
                .py(px(1.))
                .rounded(px(SMALL_RADIUS))
                .border_1()
                .border_color(rgb(t.rule_strong))
                .text_size(px(10.))
                .text_color(rgb(t.text_3))
                .child(badge.to_owned()),
        )
        .when(on, |d| {
            d.child(
                div()
                    .flex_none()
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(if dialog { t.text } else { t.text_2 }))
                    .child(tr("theme.active")),
            )
        });
    let face = div()
        .w_full()
        .relative()
        .flex()
        .flex_col()
        .child(preview(c, if dialog { 104. } else { 119. }))
        .child(foot);
    let Place::Dialog { ring } = place else {
        return face;
    };
    // The frame of a dialog card. The active card and the card with the
    // keys have a second line outside it.
    let line = if ring {
        Some(t.text)
    } else if on {
        Some(t.sel_bar)
    } else {
        None
    };
    face.bg(rgb(t.bg_panel))
        .border_1()
        .border_color(rgb(line.unwrap_or(t.rule_strong)))
        .when_some(line, |d, c| {
            d.shadow(vec![BoxShadow {
                color: rgb(c).into(),
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(1.),
                inset: false,
            }])
        })
}

/// `.tc-mode` and `.tc-swatch.all`: a quiet word button of the filter. The
/// fill is `height` px high inside the button's full click area.
pub fn filter_word<E: Styled + InteractiveElement + ParentElement>(
    b: E,
    id: &str,
    word: &str,
    on: bool,
    pad: f32,
    height: f32,
    t: Tokens,
) -> E {
    let group = SharedString::from(format!("tc-word:{id}:hover"));
    b.group(group.clone())
        .flex()
        .items_center()
        .justify_center()
        .h_full()
        .flex_none()
        .px(px(2.))
        .child(
            div()
                .h(px(height))
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .px(px(pad))
                .rounded(px(CONTROL_RADIUS))
                .text_size(px(LABEL_SIZE))
                .whitespace_nowrap()
                .text_color(rgb(if on { t.text } else { t.text_3 }))
                .when(on, |d| d.bg(t.btn_fill()))
                .group_hover(group, |s| s.bg(t.btn_fill()).text_color(rgb(t.text)))
                .child(word.to_owned()),
        )
}

/// `.tc-swatch`: the swatch of one color family. Selected: a ring inside it.
pub fn swatch_radio(b: Radio, family: &'static str, color: u32, on: bool, t: Tokens) -> Radio {
    b.accessibility_label(family_name(family))
        .checked(on)
        .size(px(20.))
        .flex_none()
        .rounded(px(SMALL_RADIUS))
        .bg(rgb(color))
        .border_1()
        .border_color(rgb(if on { t.text } else { color }))
        .when(!on, |d| d.hover(|s| s.border_color(rgb(t.text_3))))
        .when(on, |d| {
            d.child(
                div()
                    .size_full()
                    .rounded(px(3.))
                    .border_2()
                    .border_color(rgb(t.bg_panel)),
            )
        })
}

impl Workspace {
    /// `.tc-tool`: an icon button of the filter, a row wide. `name`: what it does.
    pub(crate) fn tool_button(
        &self,
        b: Button,
        id: &'static str,
        name: &'static str,
        paths: &str,
    ) -> Button {
        let t = self.tokens;
        let ink = t.text_3;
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
        b.accessibility_label(name)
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
                    .rounded(px(CONTROL_RADIUS))
                    .group_hover(group, |s| s.bg(t.btn_fill()))
                    .child(img(image).size(px(16.))),
            )
    }

    /// Import themes…: the files come from the system's file picker. `done`
    /// has the errors of the import.
    pub(crate) fn themes_import(
        &mut self,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Vec<String>, &mut Context<Self>) + 'static,
    ) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(tr("theme.importTitle").into()),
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
                    done,
                );
                cx.notify();
            });
        })
        .detach();
    }

    /// Open theme folder: the folder opens in the system's file manager.
    /// `done` has the fault, if any.
    pub(crate) fn themes_folder(
        &mut self,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Option<String>, &mut Context<Self>) + 'static,
    ) {
        self.bg(
            cx,
            || -> Option<String> {
                let open = || -> Result<(), String> {
                    let path: PathBuf = skiff_core::theme::theme_dir()
                        .ok_or_else(|| "Cannot find the theme folder".to_owned())?;
                    skiff_core::private_file::create_dir_all(&path).map_err(|e| e.to_string())?;
                    skiff_core::open::open_default(&path).map_err(|e| format!("{e:#}"))
                };
                open().err()
            },
            done,
        );
    }
}
