//! The theme dialog of a project, a group and a session, as `pickTheme` of
//! `appearance/themeCards.ts` does it: a modal of theme cards under a line
//! that names the scope. The search has the keys when it opens. Down goes
//! from the search into the cards, at the active one. The arrows, Home and
//! End go between cards, and Up from the top line goes back to the search.
//! A press on a card, or Enter or Space on it, applies the theme and closes.
//! Esc, the Esc button and a press outside close and change nothing. The
//! row or the terminal that had the keys has them again after it closes.
//! The search and the two filters stay as they are for the next dialog.
use crate::i18n;
use std::cell::RefCell;

use gpui::{
    AnyElement, App, Axis, BoxShadow, ClickEvent, Context, Entity, FocusHandle, FontWeight,
    InteractiveElement, IntoElement, Modifiers, MouseButton, ParentElement, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, TextRun, Window,
    base::{Button, Dialog, DialogBackdrop, DialogPopup, DialogTitle, Radio, RadioGroup, Toggle},
    div, font, point,
    prelude::FluentBuilder,
    px, rgb,
};
use skiff_core::theme::DEFAULT_THEME;

use crate::{
    Workspace,
    inputs::Look,
    prompt::{HOST, scroll, scrolled, stop, stop_with_keys},
    theme::{CONTROL_RADIUS, Tokens},
    theme_cards::{
        self, CARD_MIN, Card, FAMILIES, ICON_FOLDER, ICON_IMPORT, MODES, Place, card_of,
    },
    ui::Act,
};

/// The search field.
pub const FIELD: &str = "theme.pick";
/// The Esc button, and the start of a card's stop name. The rest is the
/// theme's id: none for the card of the level above.
const CLOSE: &str = "tc-x";
const CARD: &str = "tc-card:";
/// The stops of the filter: a brightness word, a swatch and the two tools.
const MODE: &str = "tc-mode:";
const SWATCH: &str = "tc-swatch:";
const IMPORT: &str = "tc-import";
const FOLDER: &str = "tc-folder";
/// The list that scrolls: the filter, then the lines of cards.
const BODY: &str = "theme.pick";
/// `.tc-panel` and `.tc-body`: the dialog's width, and the space at its sides.
const WIDTH: f32 = 920.;
const SIDE: f32 = 20.;
const GAP: f32 = 16.;

/// `pickerFilters`: the search and the filters of the last dialog.
#[derive(Default)]
struct Filters {
    query: String,
    family: Option<&'static str>,
    mode: Option<&'static str>,
}

thread_local! {
    static FILTERS: RefCell<Filters> = RefCell::default();
}

/// What a pick changes.
pub enum Scope {
    /// One session, or each session of a group.
    Sessions(Vec<String>),
    Project(String),
}

/// The open dialog.
pub struct Pick {
    title: String,
    /// The line under the title: what the theme applies to.
    words: &'static str,
    scope: Scope,
    /// The first card clears the choice: its name, and the theme of the level above.
    none_label: &'static str,
    none: Option<Card>,
    /// The id of the active card. `None`: the first card.
    active: Option<String>,
    cards: Vec<Card>,
    /// The words in place of the count: the errors of an import.
    status: Option<String>,
}

/// One card on screen: its theme id, its picture, its name and its badge.
struct Shown<'a> {
    id: Option<&'a str>,
    card: &'a Card,
    label: &'a str,
    badge: &'a str,
}

impl Shown<'_> {
    fn stop_name(&self) -> String {
        format!("{CARD}{}", self.id.unwrap_or_default())
    }
}

impl Pick {
    /// The cards in order. The first card is no theme: no filter hides it.
    fn shown(&self, query: &str) -> Vec<Shown<'_>> {
        let (family, mode) = FILTERS.with_borrow(|f| (f.family, f.mode));
        let query = query.to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        let none = self.none.iter().map(|card| Shown {
            id: None,
            card,
            label: self.none_label,
            badge: i18n::tr("theme.default"),
        });
        none.chain(
            self.cards
                .iter()
                .filter(|c| c.shows(&words, family, mode))
                .map(|card| Shown {
                    id: Some(&card.id),
                    card,
                    label: &card.name,
                    badge: theme_cards::family_name(card.family),
                }),
        )
        .collect()
    }
}

/// The width of 12px words in the desktop app. Its Inter is the variable
/// face, which sets small text wider than the static face here. With these
/// widths the filter wraps on the same counts as the desktop one.
fn word_width(window: &Window, words: &str) -> f32 {
    let run = TextRun {
        len: words.len(),
        font: font("Inter"),
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(words.to_owned().into(), px(12.), &[run], None);
    (f32::from(line.width) * 1.045).round()
}

/// As many columns as cards of the least width fit in the dialog.
fn columns(window: &Window) -> usize {
    let panel = WIDTH.min(f32::from(window.viewport_size().width) - 32.);
    let room = panel - 2. - 2. * SIDE;
    (((room + GAP) / (CARD_MIN + GAP)).floor() as usize).max(1)
}

/// `nextCard`: the card a key lands on. Up and Down keep to the nearest
/// column, and the ends stop.
fn next_card(n: usize, at: usize, cols: usize, key: &str) -> usize {
    match key {
        "home" => 0,
        "end" => n - 1,
        "left" => at.saturating_sub(1),
        "right" => (at + 1).min(n - 1),
        "up" if at >= cols => at - cols,
        // No card is under this one in the next line: its last card is the nearest.
        "down" if at / cols < (n - 1) / cols => (at + cols).min(n - 1),
        _ => at,
    }
}

/// The dialog over the Kit's `Dialog`: the ground and the panel.
#[derive(IntoElement)]
struct Panel {
    view: Entity<Workspace>,
    focus: FocusHandle,
    t: Tokens,
    title: String,
    content: Vec<AnyElement>,
    /// The search has the keys.
    field: bool,
    /// Where the page starts: under the window's own title bar and the menu bar.
    top: f32,
}

impl RenderOnce for Panel {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = self.t;
        let room = window.viewport_size();
        // The control with the keys went: the Esc button has them.
        if !self.field && !self.focus.contains_focused(window, cx) {
            window.focus(&stop(CLOSE, cx), cx);
        }
        let close = |view: &Entity<Workspace>| {
            let view = view.clone();
            move |window: &mut Window, cx: &mut App| {
                view.update(cx, |this, cx| {
                    this.close_theme_pick(window, cx);
                    cx.notify();
                });
            }
        };
        let escape = close(&self.view);
        let ground = close(&self.view);
        let enter = self.view.clone();
        let top = px(self.top);
        Dialog::new(cx)
            // `position: fixed; inset: 0` centers the dialog in the page.
            .pt(top)
            .focus_handle(self.focus)
            .accessibility_label(self.title)
            // The app closes the dialog.
            .on_cancel(move |_, window, cx| {
                escape(window, cx);
                false
            })
            // Enter presses the card or the button with the keys.
            .on_ok(move |_, window, cx| {
                enter.update(cx, |this, cx| {
                    this.theme_pick_enter(window, cx);
                    cx.notify();
                });
                false
            })
            .backdrop(
                DialogBackdrop::new()
                    .absolute()
                    .size_full()
                    // The scrim covers the page. The window's own bars stay clear.
                    .child(
                        div()
                            .absolute()
                            .top(top)
                            .left_0()
                            .right_0()
                            .bottom_0()
                            .bg(t.scrim()),
                    )
                    .child(
                        // What is under the dialog takes no pointer. A press here closes.
                        div()
                            .id("theme-pick-ground")
                            .absolute()
                            .size_full()
                            .occlude()
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                cx.stop_propagation();
                                ground(window, cx);
                            }),
                    ),
            )
            .popup(
                DialogPopup::new()
                    .w(px(WIDTH))
                    .max_w(room.width - px(32.))
                    .max_h(room.height - top - px(64.))
                    .flex()
                    .flex_col()
                    .rounded(px(8.))
                    .overflow_hidden()
                    .bg(rgb(t.bg_panel))
                    .border_1()
                    .border_color(rgb(t.rule_strong))
                    .text_size(px(13.))
                    .text_color(rgb(t.text))
                    .font_family("Inter")
                    .children(self.content),
            )
    }
}

impl Workspace {
    /// Opens the dialog. `above`: the theme id of the level above, which the
    /// first card shows. `active`: the scope's own theme.
    pub(crate) fn open_theme_pick(
        &mut self,
        title: String,
        words: &'static str,
        none_label: &'static str,
        above: Option<String>,
        active: Option<String>,
        scope: Scope,
    ) {
        self.ctx = None;
        let themes = skiff_core::theme::list();
        // `knownTheme`: a theme that is gone reads as the default one.
        let known = |id: Option<&str>| {
            id.filter(|id| themes.iter().any(|t| t.id == *id))
                .unwrap_or(DEFAULT_THEME)
                .to_owned()
        };
        let above = known(above.as_deref());
        let none = themes.iter().find(|t| t.id == above).map(card_of);
        let cards: Vec<Card> = themes.iter().map(card_of).collect();
        let query = FILTERS.with_borrow_mut(|f| {
            if f.family.is_some_and(|f| !cards.iter().any(|c| c.family == f)) {
                f.family = None;
            }
            f.query.clone()
        });
        self.input_open(FIELD, &query);
        self.theme_pick = Some(Pick {
            title,
            words,
            scope,
            none_label,
            none,
            active,
            cards,
            status: None,
        });
    }

    /// The dialog goes and changes nothing. The keys go back to what had them.
    pub(crate) fn close_theme_pick(&mut self, _: &mut Window, _: &mut Context<Self>) {
        if self.theme_pick.take().is_none() {
            return;
        }
        let query = self.input_text(FIELD).to_owned();
        FILTERS.with_borrow_mut(|f| f.query = query);
        self.inputs_clear(FIELD);
        if self.input_focused(FIELD) {
            self.input_focus = None;
        }
    }

    /// A card: the dialog closes, then the scope takes the theme. `None`:
    /// the theme of the level above again.
    fn theme_pick_choose(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scope) = self.theme_pick.as_mut().map(|p| {
            std::mem::replace(&mut p.scope, Scope::Sessions(Vec::new()))
        }) else {
            return;
        };
        self.close_theme_pick(window, cx);
        let act = match scope {
            Scope::Sessions(ids) => Act::SetSessionTheme(ids, id),
            Scope::Project(name) => Act::SetProjectTheme(name, id),
        };
        self.run(act, window, cx);
    }

    /// Enter: the card or the button with the keys is pressed. The Kit's
    /// dialog takes Enter before a control has it, and sends it here.
    fn theme_pick_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = stop_with_keys(window) else {
            return;
        };
        if name == CLOSE {
            self.close_theme_pick(window, cx);
        } else if let Some(id) = name.strip_prefix(CARD) {
            let id = (!id.is_empty()).then(|| id.to_owned());
            self.theme_pick_choose(id, window, cx);
        } else if name.starts_with(MODE) || name.starts_with(SWATCH) {
            self.pick_theme_filter(&name);
        } else if name == IMPORT {
            self.theme_pick_import(cx);
        } else if name == FOLDER {
            self.theme_pick_folder(cx);
        }
    }

    fn pick_theme_filter(&mut self, name: &str) {
        FILTERS.with_borrow_mut(|f| {
            if let Some(word) = name.strip_prefix(MODE) {
                let word = MODES.into_iter().find(|m| *m == word);
                f.mode = if f.mode == word { None } else { word };
            } else if let Some(family) = name.strip_prefix(SWATCH) {
                f.family = FAMILIES.into_iter().map(|f| f.0).find(|f| *f == family);
            }
        });
        if let Some(p) = &mut self.theme_pick {
            p.status = None;
        }
    }

    /// Import themes…: the cards are read again, and the errors show in place of the count.
    fn theme_pick_import(&mut self, cx: &mut Context<Self>) {
        self.themes_import(cx, |this, errors, _| {
            this.theme_pick_reload();
            if let Some(p) = &mut this.theme_pick {
                p.status = (!errors.is_empty()).then(|| errors.join("; "));
            }
        });
    }

    fn theme_pick_folder(&mut self, cx: &mut Context<Self>) {
        self.themes_folder(cx, |this, fault, _| {
            if let (Some(e), Some(p)) = (fault, &mut this.theme_pick) {
                p.status = Some(e);
            }
        });
    }

    /// The search changed: the count shows again in place of other words.
    pub(crate) fn theme_pick_typed(&mut self) {
        let query = self.input_text(FIELD).to_owned();
        FILTERS.with_borrow_mut(|f| f.query = query);
        if let Some(p) = &mut self.theme_pick {
            p.status = None;
        }
    }

    /// The themes on disk changed: the cards are read again.
    fn theme_pick_reload(&mut self) {
        let Some(p) = &mut self.theme_pick else { return };
        p.cards = skiff_core::theme::list().iter().map(card_of).collect();
        FILTERS.with_borrow_mut(|f| {
            if f.family.is_some_and(|f| !p.cards.iter().any(|c| c.family == f)) {
                f.family = None;
            }
        });
    }

    /// A key while the dialog is open. False: the key is the search's own.
    /// The Kit takes Tab, Enter, Space and Escape from a card or a button
    /// before the window has them. They are here from the search.
    pub fn theme_pick_key(
        &mut self,
        key: &str,
        m: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let bare = !m.control && !m.alt && !m.platform;
        match key {
            "escape" => {
                self.close_theme_pick(window, cx);
                return true;
            }
            "tab" if bare => {
                self.dialog_tab(m.shift, window, cx);
                return true;
            }
            "enter" => return true,
            _ => {}
        }
        let step = matches!(key, "left" | "right" | "up" | "down" | "home" | "end") && bare;
        let Some(p) = &self.theme_pick else {
            return true;
        };
        let shown = p.shown(self.input_text(FIELD));
        let names: Vec<String> = shown.iter().map(Shown::stop_name).collect();
        let cols = columns(window);
        // Down from the search goes into the cards, at the active theme.
        // Left and Right stay in the text.
        if self.input_focused(FIELD) {
            if !step {
                return false;
            }
            if key != "down" || names.is_empty() {
                return key == "up";
            }
            let at = shown
                .iter()
                .position(|s| s.id == p.active.as_deref())
                .unwrap_or(0);
            self.input_focus = None;
            stop(&names[at], cx).focus(window, cx);
            scroll(BODY).scroll_to_item(1 + at / cols);
            return true;
        }
        // The arrows go between cards. Up from the top line goes back to the search.
        let Some(at) = stop_with_keys(window).and_then(|n| names.iter().position(|c| *c == n))
        else {
            return true;
        };
        if !step {
            return true;
        }
        let next = next_card(names.len(), at, cols, key);
        if key == "up" && next == at {
            self.input_focus = Some(FIELD.to_owned());
            scroll(BODY).scroll_to_item(0);
        } else {
            stop(&names[next], cx).focus(window, cx);
            scroll(BODY).scroll_to_item(1 + next / cols);
        }
        true
    }

    /// A control of the filter in the dialog: it shows a 1px line when it
    /// has the keys after keyboard use.
    fn pick_stop<E: Styled + StatefulInteractiveElement>(&self, control: E) -> E {
        let t = self.tokens;
        control
            .cursor_pointer()
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(move |s| s.border_color(rgb(t.text_3)))
    }

    /// `.tc-tools`: the search, the brightness words, the color swatches,
    /// the two tools and the count. They wrap when the dialog is narrow.
    fn pick_tools(&self, p: &Pick, shown: usize, window: &Window, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let (family, mode) = FILTERS.with_borrow(|f| (f.family, f.mode));
        let look = Look {
            mono: false,
            size: crate::theme::BODY_SIZE,
            medium: false,
        };
        let search = self
            .field_box("tc-search", FIELD)
            .h(px(40.))
            .flex_1()
            .min_w(px(240.))
            .child(self.input_el(FIELD, look, t.text, i18n::tr("theme.search"), window, cx));
        let filter = |name: String| {
            let press = cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.pick_theme_filter(&name);
                cx.notify();
            });
            move |_: bool, event: &ClickEvent, window: &mut Window, cx: &mut App| {
                press(event, window, cx)
            }
        };
        // A second click on the pressed word clears the filter.
        let modes = MODES.map(|word| {
            let on = mode == Some(word);
            let name = format!("{MODE}{word}");
            let label = i18n::tr(match word {
                "Light" => "theme.light",
                "Soft" => "theme.soft",
                _ => "theme.dark",
            });
            let b = self
                .pick_stop(Toggle::new(SharedString::from(name.clone())))
                .track_focus(&stop(&name, cx))
                .accessibility_label(label)
                .pressed(on)
                .on_change(filter(name));
            theme_cards::filter_word(b, word, label, on, 8., 28., t)
                .px(px(1.))
                .w(px(word_width(window, label) + 20.))
        });
        // One swatch for each color family in the list. All clears the filter.
        let radio = |family: &str| {
            let name = format!("{SWATCH}{family}");
            Radio::new(SharedString::from(name.clone()))
                .track_focus(&stop(&name, cx))
                .on_change(filter(name))
        };
        let all = self
            .pick_stop(radio("all"))
            .line_height(gpui::relative(1.))
            .checked(family.is_none())
            .accessibility_label(i18n::tr("theme.all"));
        let mut swatches = vec![
            theme_cards::filter_word(
                all,
                "all",
                i18n::tr("theme.all"),
                family.is_none(),
                4.,
                20.,
                t,
            )
            .h(px(20.))
            .px(px(1.))
            .w(px(word_width(window, i18n::tr("theme.all")) + 12.))
            .into_any_element(),
        ];
        for (name, color) in FAMILIES {
            if !p.cards.iter().any(|c| c.family == name) {
                continue;
            }
            let on = family == Some(name);
            let b = radio(name)
                .cursor_pointer()
                // Focused: a ring outside the swatch.
                .focus_visible(move |mut s| {
                    s.box_shadow = Some(vec![
                        BoxShadow {
                            color: rgb(t.bg_panel).into(),
                            offset: point(px(0.), px(0.)),
                            blur_radius: px(0.),
                            spread_radius: px(1.),
                            inset: false,
                        },
                        BoxShadow {
                            color: rgb(t.text).into(),
                            offset: point(px(0.), px(0.)),
                            blur_radius: px(0.),
                            spread_radius: px(3.),
                            inset: false,
                        },
                    ]);
                    s
                });
            swatches.push(theme_cards::swatch_radio(b, name, color, on, t).into_any_element());
        }
        let import = self
            .tool_button(
                self.pick_stop(Button::new(IMPORT).track_focus(&stop(IMPORT, cx))),
                IMPORT,
                i18n::tr("theme.import"),
                ICON_IMPORT,
            )
            .h(px(40.))
            .on_click(cx.listener(|this, _, _, cx| this.theme_pick_import(cx)));
        let folder = self
            .tool_button(
                self.pick_stop(Button::new(FOLDER).track_focus(&stop(FOLDER, cx))),
                FOLDER,
                i18n::tr("theme.openFolder"),
                ICON_FOLDER,
            )
            .h(px(40.))
            .on_click(cx.listener(|this, _, _, cx| this.theme_pick_folder(cx)));
        let status = p
            .status
            .clone()
            .unwrap_or_else(|| theme_cards::count_words(shown, p.cards.len()));
        div()
            .flex_none()
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .child(search)
            .child(div().h(px(40.)).flex_none().flex().children(modes))
            .child(
                RadioGroup::new("tc-dialog-families")
                    .axis(Axis::Horizontal)
                    .min_h(px(40.))
                    .max_w_full()
                    .flex_none()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(4.))
                    .gap_y(px(20.))
                    .px(px(8.))
                    .py(px(9.))
                    .children(swatches),
            )
            .child(import)
            .child(folder)
            .child(
                div()
                    .py(px(8.))
                    .min_w(px(word_width(window, &status)))
                    .max_w_full()
                    .text_size(px(12.))
                    .line_height(px(15.))
                    .text_color(rgb(t.text_3))
                    .child(status),
            )
            .into_any_element()
    }

    /// `.tc-card` in the dialog: focus moves independently of the applied theme.
    fn pick_card(
        &self,
        s: &Shown,
        on: bool,
        position: (usize, usize),
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let name = s.stop_name();
        let handle = stop(&name, cx);
        let ring = self.kbd && handle.is_focused(window);
        let id = s.id.map(str::to_owned);
        let group = SharedString::from(format!("{name}:hover"));
        let confirm = cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.theme_pick_choose(id.clone(), window, cx);
            cx.notify();
        });
        crate::controls::dialog_radio(name.into(), on, confirm)
            .set_position(position.0, position.1)
            .flex()
            .items_center()
            .justify_center()
            .line_height(gpui::relative(1.))
            .track_focus(&handle)
            .accessibility_label(s.label.to_owned())
            .cursor_pointer()
            .group(group.clone())
            .flex_1()
            .min_w_0()
            .text_color(rgb(if ring { t.text } else { t.text_2 }))
            .group_hover(group, |s| s.text_color(rgb(t.text)))
            .child(theme_cards::card_face(
                s.card,
                s.label,
                s.badge,
                on,
                Place::Dialog { ring },
                t,
            ))
            .into_any_element()
    }

    pub fn theme_pick_view(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let p = self.theme_pick.as_ref()?;
        let t = self.tokens;
        let group = SharedString::from("tc-x:hover");
        // `.tc-head`: the title, then the Esc button over the head's full height.
        let head = div()
            .h(px(56.))
            .flex_none()
            .flex()
            .items_center()
            .pl(px(SIDE))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                DialogTitle::new()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(16.))
                    .font_weight(FontWeight::BOLD)
                    .child(p.title.clone()),
            )
            .child(
                Button::new(CLOSE)
                    .track_focus(&stop(CLOSE, cx))
                    .accessibility_label(i18n::tr("dialog.close"))
                    .cursor_pointer()
                    .group(group.clone())
                    .h_full()
                    .flex_none()
                    .px(px(SIDE - 1.))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .focus_visible(move |s| s.border_color(rgb(t.text_3)))
                    .child(
                        div()
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(rgb(t.rule_strong))
                            .font_family("JetBrains Mono")
                            .text_size(px(11.))
                            .text_color(rgb(t.text_2))
                            .group_hover(group, |s| {
                                s.border_color(rgb(t.text_3)).text_color(rgb(t.text))
                            })
                            .child("Esc"),
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.close_theme_pick(window, cx);
                        cx.notify();
                    })),
            )
            .into_any_element();
        // `.tc-scope`
        let scope = div()
            .flex_none()
            .px(px(SIDE))
            .py(px(10.))
            .border_b_1()
            .border_color(rgb(t.rule))
            .text_size(px(12.))
            .line_height(px(15.))
            .text_color(rgb(t.text_3))
            .child(p.words)
            .into_any_element();
        let shown = p.shown(self.input_text(FIELD));
        let themes = shown.iter().filter(|s| s.id.is_some()).count();
        let cols = columns(window);
        // `.tc-body`: the filter and the grid scroll as one.
        let mut list = div()
            .id("tc-body")
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .px(px(SIDE))
            .pt(px(16.))
            .pb(px(20.))
            .child(self.pick_tools(p, themes, window, cx));
        for (i, line) in shown.chunks(cols).enumerate() {
            let mut cells: Vec<AnyElement> = line
                .iter()
                .enumerate()
                .map(|(col, s)| {
                    self.pick_card(
                        s,
                        s.id == p.active.as_deref(),
                        (i * cols + col + 1, shown.len()),
                        window,
                        cx,
                    )
                })
                .collect();
            // A short last line keeps the width of its cards.
            for _ in line.len()..cols {
                cells.push(div().flex_1().min_w_0().into_any_element());
            }
            list = list.child(
                div()
                    .flex_none()
                    .flex()
                    .gap(px(GAP))
                    .when(i > 0, |d| d.mt(px(GAP)))
                    .children(cells),
            );
        }
        Some(
            Panel {
                view: cx.entity(),
                focus: stop(HOST, cx),
                t,
                title: p.title.clone(),
                content: vec![head, scope, scrolled(BODY, list, t).into_any_element()],
                field: self.input_focus.is_some(),
                top: self.title_h() + self.menu_bar_height(),
            }
            .into_any_element(),
        )
    }
}
