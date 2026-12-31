//! Settings › Appearance, as the appearance page of `appearance/settings.ts`
//! and `appearance/themeCards.ts` draw it: the Avatar finish row with its
//! sample faces, then the app theme as a grid of cards with a filter.
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use gpui::{
    AnyElement, Axis, Context, FontWeight, Image, ImageFormat, InteractiveElement, IntoElement,
    ParentElement, SharedString, Styled, Window,
    base::{Button, Radio, RadioGroup, Toggle},
    div, img, phi,
    prelude::FluentBuilder,
    px, rgb,
};
use skiff_core::theme::{DEFAULT_THEME, TerminalTheme};

use super::{
    kit::Col,
    label_end, page_width,
    stops::{At, Kind, Run},
};
use crate::i18n::tr;
use crate::{
    Workspace,
    face::{self, Finish},
    inputs::Look,
    store,
    theme,
    theme_cards::{
        self, CARD_MIN, Card, FAMILIES, ICON_FOLDER, ICON_IMPORT, MODES, Place, card_of, family_name,
    },
};

/// The key of the search field, and of the Avatar finish picker.
const SEARCH: &str = "set.appearance.search";
const FINISH: &str = "set.appearance.finish";
/// Where the finish is kept, as the desktop app's local storage names it.
const FINISH_KEY: &str = "skiff.avatarFinish";

/// `.set-finish`: the width of the picker of the Avatar finish row, between
/// the label and the sample faces.
const FINISH_PICK: f32 = 200.;
/// The side of a sample face.
const SAMPLE_PX: f32 = 28.;

const FINISHES: [(&str, &str); 3] = [
    ("plush", "skipper.finish.plush"),
    ("gummy", "skipper.finish.gummy"),
    ("flat", "skipper.finish.flat"),
];

// Revisions survive Settings close and reopen. Each file's writer orders
// the writes. Skip superseded picks and ignore their late errors.
static THEME_REVISION: AtomicU64 = AtomicU64::new(0);
static FINISH_REVISION: AtomicU64 = AtomicU64::new(0);

/// What the page keeps while Settings is open.
#[derive(Default)]
pub struct State {
    themes: Vec<TerminalTheme>,
    cards: Vec<Card>,
    /// The color family and the brightness the grid shows. `None`: all.
    family: Option<&'static str>,
    mode: Option<&'static str>,
    load: Arc<()>,
    /// One seed for each sample face.
    seeds: Vec<u32>,
    /// The words in place of the count: the errors of an import.
    status: Option<String>,
    pub(super) error: Option<String>,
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

    /// The active card follows the window, including a pick still being saved.
    fn look_load(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.settings.as_mut() else {
            return;
        };
        s.appearance.load = Arc::new(());
        let load = s.appearance.load.clone();
        let revision = THEME_REVISION.load(Ordering::Relaxed);
        self.bg(
            cx,
            || {
                let themes = skiff_core::theme::list();
                let fault = skiff_core::config::client::load()
                    .err()
                    .map(|e| format!("{e:#}"));
                (themes, fault)
            },
            move |this, (themes, fault), _| {
                let Some(s) = this.settings.as_mut() else {
                    return;
                };
                let a = &mut s.appearance;
                if !Arc::ptr_eq(&load, &a.load) {
                    return;
                }
                if fault.is_some() && THEME_REVISION.load(Ordering::Relaxed) == revision {
                    a.error = fault;
                }
                a.cards = themes.iter().map(card_of).collect();
                a.themes = themes;
                if let Some(f) = a.family
                    && !a.cards.iter().any(|c| c.family == f)
                {
                    a.family = None;
                }
            },
        );
    }

    fn save_appearance(
        &self,
        writer: &store::Writer,
        latest: &'static AtomicU64,
        write: impl FnOnce() -> Result<(), String> + Send + 'static,
        report: impl FnOnce(&mut Self, String) + 'static,
        cx: &mut Context<Self>,
    ) {
        let revision = latest.fetch_add(1, Ordering::Relaxed) + 1;
        let reply = writer.with_reply("appearance", move |tx| {
            let result = if latest.load(Ordering::Relaxed) == revision {
                // A failed pick must not stop the writer or strand later saves.
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(write))
                    .unwrap_or_else(|_| Err("appearance save panicked".into()))
            } else {
                Ok(())
            };
            if let Err(Err(error)) = tx.send(result) {
                eprintln!("skiff-gpui: {error}");
            }
        });
        Self::window_task(cx, reply, move |view, result, cx| {
            if let Err(e) = result.unwrap_or_else(|e| Err(e.to_string()))
                && latest.load(Ordering::Relaxed) == revision
            {
                report(view, e);
                cx.notify();
            }
        })
        .detach();
    }

    /// A click on a card: the app wears the theme at once, then the setting is saved.
    fn look_pick_theme(&mut self, id: &str, cx: &mut Context<Self>) {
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
            s.appearance.error = None;
            s.appearance.status = None;
        }
        let id = picked.id;
        self.save_appearance(
            &store::THEMES,
            &THEME_REVISION,
            move || skiff_core::config::set_app_theme(Some(&id)).map_err(|e| format!("{e:#}")),
            |this, e| {
                if let Some(s) = this.settings.as_mut() {
                    s.appearance.error = Some(e);
                } else {
                    this.error = Some(e);
                }
            },
            cx,
        );
    }

    /// Import themes…: the files come from the system's file picker.
    fn look_import_themes(&mut self, cx: &mut Context<Self>) {
        self.themes_import(cx, |this, errors, cx| {
            if let Some(s) = this.settings.as_mut() {
                s.appearance.status = (!errors.is_empty()).then(|| errors.join("; "));
            }
            this.look_load(cx);
        });
    }

    /// Open theme folder: the folder opens in the system's file manager.
    fn look_open_folder(&mut self, cx: &mut Context<Self>) {
        self.themes_folder(cx, |this, fault, _| {
            if let (Some(e), Some(s)) = (fault, this.settings.as_mut()) {
                s.appearance.status = Some(e);
            }
        });
    }

    /// The search gave up the keys: the grid shows its words already.
    pub fn commit_appearance(&mut self, _key: &str, _text: &str, _cx: &mut Context<Self>) {}

    /// A pick in the Avatar finish picker.
    pub fn pick_appearance(&mut self, key: &str, value: &str, cx: &mut Context<Self>) {
        if self.look_pick(key, value, cx) || key != FINISH {
            return;
        }
        let finish = Finish::parse(value);
        // Every face in the window takes the finish at once.
        self.avatar_finish = finish;
        self.faces.borrow_mut().clear();
        self.save_appearance(
            &store::PREFERENCES,
            &FINISH_REVISION,
            move || store::try_set(FINISH_KEY, Some(finish.as_str())).map_err(|e| format!("{e:#}")),
            |this, e| this.error = Some(e),
            cx,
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
        let finish = self.avatar_finish;
        let label = div()
            .px(px(12.))
            .truncate()
            .font_weight(FontWeight::MEDIUM)
            .child(tr("skipper.finish"))
            .into_any_element();
        let shown = FINISHES
            .iter()
            .find(|f| f.0 == finish.as_str())
            .map_or_else(|| tr("skipper.finish.plush"), |f| tr(f.1));
        let picker = self.set_picker(
            FINISH,
            tr("skipper.finish"),
            shown,
            false,
            FINISHES
                .iter()
                .map(|(value, label)| ((*value).to_owned(), tr(label).to_owned()))
                .collect(),
            finish.as_str(),
            cx,
        );
        // As many faces as fit the strip, on one line.
        let (gap, pad) = (8., 12.);
        let label_w = label_end(width).0;
        let room = width - label_w - FINISH_PICK - 2. * pad;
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
        let cols = [Col::W(label_w), Col::W(FINISH_PICK), Col::Grow];
        self.set_row(&cols, vec![label, picker, strip])
            .into_any_element()
    }

    fn look_radio(
        &self,
        id: String,
        run: Run,
        (inset, radius): (f32, f32),
        cx: &Context<Self>,
    ) -> Radio {
        let (mark, handle) = self.stop_made(&id, Kind::Press, inset, radius, cx);
        let view = cx.entity();
        Radio::new(SharedString::from(id.clone()))
            .relative()
            .line_height(phi())
            .when_some(handle, |b, h| b.track_focus(&h))
            .cursor_pointer()
            .child(mark)
            .on_change(move |_, event, window, cx| {
                view.update(cx, |this, _| this.stop_take(&id));
                run(event, window, cx);
            })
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
        self.tool_button(self.stop_btn(id, Some(run), (0., 6.), cx), id, name, paths)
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
            size: crate::theme::BODY_SIZE,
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
                .child(self.input_el(SEARCH, look, t.text, tr("theme.search"), window, cx)),
        );
        // A second click on the pressed word clears the filter.
        let mut modes = Vec::new();
        for mode in MODES {
            let on = a.mode == Some(mode);
            let label = match mode {
                "Dark" => tr("theme.dark"),
                "Soft" => tr("theme.soft"),
                _ => tr("theme.light"),
            };
            let id = format!("tc-word:{mode}");
            let (mark, handle) = self.stop_made(&id, Kind::Press, 0., theme::CONTROL_RADIUS, cx);
            let view = cx.entity();
            let toggle = Toggle::new(SharedString::from(id.clone()))
                .pressed(on)
                .accessibility_label(label)
                .relative()
                .line_height(phi())
                .when_some(handle, |b, h| b.track_focus(&h))
                .cursor_pointer()
                .child(mark)
                .on_change(move |pressed, _, _, cx| {
                    view.update(cx, |this, cx| {
                        this.stop_take(&id);
                        if let Some(s) = this.settings.as_mut() {
                            s.appearance.mode = pressed.then_some(mode);
                            s.appearance.status = None;
                        }
                        cx.notify();
                    });
                });
            modes.push(theme_cards::filter_word(
                toggle, mode, label, on, 8., 28., t,
            ));
        }
        let family_run = |family| {
            Self::press(cx, move |this, _, _, cx| {
                if let Some(s) = this.settings.as_mut() {
                    s.appearance.family = family;
                    s.appearance.status = None;
                }
                cx.notify();
            })
        };
        let all = self
            .look_radio(
                "tc-word:all".into(),
                family_run(None),
                (0., theme::CONTROL_RADIUS),
                cx,
            )
            .accessibility_label(tr("theme.all"))
            .checked(a.family.is_none());
        let mut swatches = vec![
            theme_cards::filter_word(all, "all", tr("theme.all"), a.family.is_none(), 4., 20., t)
                .into_any_element(),
        ];
        for (family, color) in FAMILIES {
            if !a.cards.iter().any(|c| c.family == family) {
                continue;
            }
            let on = a.family == Some(family);
            let b = self.look_radio(
                format!("tc-swatch:{family}"),
                family_run(Some(family)),
                (-2., theme::CONTROL_RADIUS),
                cx,
            );
            swatches.push(theme_cards::swatch_radio(b, family, color, on, t).into_any_element());
        }
        let mut tools = Vec::new();
        tools.push(self.look_filter_tool(
            "tc-import",
            tr("theme.import"),
            ICON_IMPORT,
            Self::press(cx, |this, _, _, cx| {
                this.look_import_themes(cx);
                cx.notify();
            }),
            cx,
        ));
        tools.push(self.look_filter_tool(
            "tc-folder",
            tr("theme.openFolder"),
            ICON_FOLDER,
            Self::press(cx, |this, _, _, cx| {
                this.look_open_folder(cx);
                cx.notify();
            }),
            cx,
        ));
        let total = a.cards.len();
        let status = a
            .status
            .clone()
            .unwrap_or_else(|| theme_cards::count_words(shown, total));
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
                RadioGroup::new("tc-families")
                    .axis(Axis::Horizontal)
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

    /// `.tc-card` in Settings: select the app theme.
    fn look_theme_card(
        &self,
        c: &Card,
        on: bool,
        position: (usize, usize),
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let id = c.id.clone();
        let run = Self::press(cx, move |this, _, _, cx| {
            this.look_pick_theme(&id, cx);
            cx.notify();
        });
        // The card's picture is solid: its ring is drawn over it.
        let card = format!("tc-card:{}", c.id);
        let ring = self.stop_ringed(&At::Stop(card.clone()));
        self.look_radio(card, run, (0., 0.), cx)
            .flex()
            .items_center()
            .justify_center()
            .accessibility_label(c.name.clone())
            .checked(on)
            .set_position(position.0, position.1)
            .flex_1()
            .min_w_0()
            .border_r_1()
            .border_b_1()
            .border_color(rgb(t.rule))
            .text_color(rgb(t.text_2))
            .hover(|s| s.text_color(rgb(t.text)))
            .child(
                theme_cards::card_face(c, &c.name, family_name(c.family), on, Place::Settings, t).when(
                    ring,
                    |d| {
                        d.child(
                            div()
                                .absolute()
                                .inset_0()
                                .border_1()
                                .border_color(rgb(t.text_3)),
                        )
                    },
                ),
            )
            .into_any_element()
    }

    /// The page: its head, the Avatar finish row, then the app theme's filter and cards.
    pub fn page_appearance(&self, window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut rows = vec![self.set_head(tr("settings.tab.appearance"), Vec::new(), cx)];
        let Some(a) = self.look_state() else {
            return rows;
        };
        let width = page_width(window);
        rows.extend(self.look_rows(width, cx));
        rows.push(self.look_finish_row(a, width, cx));
        if let Some(e) = a.error.as_deref() {
            rows.push(self.set_error(e));
        }
        rows.push(self.look_theme_band(cx));
        rows.push(self.look_glass(width, cx));
        // A color matches by its name; every word of the search must match.
        let query = self.input_text(SEARCH).to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        let shown: Vec<&Card> = a
            .cards
            .iter()
            .filter(|c| c.shows(&words, a.family, a.mode))
            .collect();
        rows.push(self.look_filter_row(a, shown.len(), window, cx));
        // As many columns as cards of the least width fit.
        let cols = ((width / CARD_MIN).floor() as usize).max(1);
        let active = self.ground.app_id().unwrap_or(DEFAULT_THEME);
        for (row, line) in shown.chunks(cols).enumerate() {
            let mut cells: Vec<AnyElement> = line
                .iter()
                .enumerate()
                .map(|(col, c)| {
                    self.look_theme_card(c, active == c.id, (row * cols + col + 1, shown.len()), cx)
                })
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
