//! The rows of Settings › Appearance over the theme grid, as
//! `appearance/settingsLanguage.ts` draws them: Language, Time zone, Clock, Menu and
//! Glass. Live Glass changes stay in the window. Normal mode saves picks
//! in `client.toml`. Language and Menu changes take effect at the next start.
use gpui::{
    AnyElement, AppContext, Bounds, Context, FontWeight, IntoElement, ParentElement, Pixels, Point,
    SharedString, Styled, div, px, rgb,
};

use std::{cell::Cell, rc::Rc};

use super::{kit::Col, label_end};
use crate::{
    Workspace,
    i18n::{self, fill, tn, tr},
    timeset,
    ui::{Act, CtxMenu, Entry, Item},
};

const LANGUAGE: &str = "set.appearance.language";
pub const ZONE: &str = "set.appearance.zone";
pub const CLOCK: &str = "set.appearance.clock";
pub const MENU: &str = "set.appearance.menu";

/// The Glass setting is saved this long after the control's last move.
const SAVE_AFTER: std::time::Duration = std::time::Duration::from_millis(300);

/// A label, a control, and a cell for what the control adds, in a page
/// `width` px wide.
fn cols(width: f32) -> [Col; 3] {
    let (label, end) = label_end(width);
    [Col::W(label), Col::Grow, Col::W(end)]
}

impl Workspace {
    fn look_label(&self, words: &'static str) -> AnyElement {
        div()
            .px(px(12.))
            .truncate()
            .font_weight(FontWeight::MEDIUM)
            .child(words)
            .into_any_element()
    }

    fn look_language_row(&self, width: f32, cx: &Context<Self>) -> AnyElement {
        let chosen = self.language_set.as_deref().map(i18n::catalog_for);
        let system = i18n::system();
        let auto = fill(tr("settings.languageAuto"), &[("name", i18n::name(system))]);
        let shown = chosen.map(i18n::name).unwrap_or(&auto);
        let mut options = Vec::new();
        if !self.language_saving {
            options.push((String::new(), auto.clone()));
            options
                .extend(i18n::LANGUAGES.map(|code| (code.to_owned(), i18n::name(code).to_owned())));
        }
        let label = tr("settings.language");
        let control = self.set_picker(
            LANGUAGE,
            label,
            shown,
            false,
            options,
            chosen.unwrap_or_default(),
            cx,
        );
        let pending = if chosen.unwrap_or(system) != i18n::current() {
            self.cell_dim(tr("settings.onRestart"))
        } else {
            self.cell_none()
        };
        self.set_row(&cols(width), vec![self.look_label(label), control, pending])
            .into_any_element()
    }

    // This setting belongs to the app. Switching Hosts cannot discard the result.
    fn save_language(&mut self, choice: Option<String>, cx: &mut Context<Self>) {
        if self.language_saving {
            return;
        }
        if let Some(settings) = self.settings.as_mut() {
            settings.appearance.error = None;
        }
        self.language_saving = true;
        let task = cx.background_spawn(async move {
            skiff_core::config::set_language(choice.as_deref())
                .map(|()| choice)
                .map_err(|e| e.to_string())
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |view, cx| {
                view.language_saving = false;
                match result {
                    Ok(choice) => view.language_set = choice,
                    Err(error) => match view.settings.as_mut() {
                        Some(settings) => settings.appearance.error = Some(error),
                        None => view.error = Some(error),
                    },
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The Time zone row: Auto (the system's), then each zone with its offset. Type to filter.
    fn look_zone_row(&self, width: f32, cx: &Context<Self>) -> AnyElement {
        let auto = fill(
            tr("settings.timeZoneAuto"),
            &[("zone", &timeset::system_zone())],
        );
        let chosen = self.time_zone.clone().filter(|z| timeset::valid(z));
        let shown = chosen.clone().unwrap_or_else(|| auto.clone());
        let place = Rc::new(Cell::new(Bounds::default()));
        let under = place.clone();
        let run = Some({
            Self::press(cx, move |this, _, _, cx| {
                // The list opens under the picker, from its left edge.
                this.look_zone_menu(under.get().bottom_left());
                cx.notify();
            })
        });
        let control = self.pick_trigger(
            "pick-zone",
            tr("settings.timeZone"),
            &shown,
            false,
            run,
            place,
            cx,
        );
        self.set_row(
            &cols(width),
            vec![
                self.look_label(tr("settings.timeZone")),
                control,
                self.cell_none(),
            ],
        )
        .into_any_element()
    }

    fn look_zone_menu(&mut self, at: Point<Pixels>) {
        let zones = timeset::zones();
        let offsets = timeset::offsets(&zones);
        let now = self.time_zone.clone().unwrap_or_default();
        let entry = |value: &str, label: String, hint: String| {
            Entry::Item(Item {
                icon: (value == now).then_some("indicators-check"),
                glyph: false,
                flip: false,
                label,
                hint,
                key: None,
                danger: false,
                disabled: false,
                act: Act::Pick(ZONE.to_owned(), value.to_owned()),
            })
        };
        let mut entries = vec![
            entry(
                "",
                fill(
                    tr("settings.timeZoneAuto"),
                    &[("zone", &timeset::system_zone())],
                ),
                String::new(),
            ),
            Entry::Sep,
        ];
        entries.extend(
            zones
                .iter()
                .zip(offsets)
                .map(|(z, off)| entry(z, z.clone(), off)),
        );
        let lit = zones.iter().position(|z| *z == now).map_or(0, |i| i + 2);
        self.ctx = Some(CtxMenu {
            title: tr("settings.timeZone").into(),
            entries,
            at,
            lit,
            pc: self.project_color(None),
            filter: true,
            ..Default::default()
        });
    }

    /// The Clock row: Auto (the app language's), 24-hour or 12-hour.
    fn look_clock_row(&self, width: f32, cx: &Context<Self>) -> AnyElement {
        let clock = if i18n::hour12() {
            tr("settings.clock12")
        } else {
            tr("settings.clock24")
        };
        let auto = fill(tr("settings.clockAuto"), &[("clock", clock)]);
        let options = vec![
            (String::new(), auto.clone()),
            ("24".to_owned(), tr("settings.clock24").to_owned()),
            ("12".to_owned(), tr("settings.clock12").to_owned()),
        ];
        let now = self.clock.clone().unwrap_or_default();
        let shown = options
            .iter()
            .find(|o| o.0 == now)
            .map_or(auto.as_str(), |o| o.1.as_str())
            .to_owned();
        let control = self.set_picker(
            CLOCK,
            tr("settings.clock"),
            &shown,
            false,
            options,
            &now,
            cx,
        );
        self.set_row(
            &cols(width),
            vec![
                self.look_label(tr("settings.clock")),
                control,
                self.cell_none(),
            ],
        )
        .into_any_element()
    }

    /// The Menu row: the header bar or the menu bar. The window takes it when it opens.
    fn look_menu_row(&self, width: f32, cx: &Context<Self>) -> AnyElement {
        let auto = crate::menubar::auto_layout();
        let auto_words = if auto == "header-bar" {
            tr("settings.menuAutoHeader")
        } else {
            tr("settings.menuAutoMenu")
        };
        let options = vec![
            (String::new(), auto_words.to_owned()),
            ("header-bar".to_owned(), tr("settings.headerBar").to_owned()),
            ("menu-bar".to_owned(), tr("settings.menuBar").to_owned()),
        ];
        let now = self.menu_set.clone().unwrap_or_default();
        let shown = options
            .iter()
            .find(|o| o.0 == now)
            .map_or(auto_words, |o| o.1.as_str())
            .to_owned();
        let control = self.set_picker(
            MENU,
            tr("settings.menuLayout"),
            &shown,
            false,
            options,
            &now,
            cx,
        );
        let wanted = self.menu_set.clone().unwrap_or_else(|| auto.to_owned());
        let pending = if wanted != self.menu_now {
            self.cell_dim(tr("settings.onRestart"))
        } else {
            self.cell_none()
        };
        self.set_row(
            &cols(width),
            vec![self.look_label(tr("settings.menu")), control, pending],
        )
        .into_any_element()
    }

    /// The Glass row: a slider from 0 to 100 in steps of 5, and its value.
    fn look_glass_row(&self, width: f32, cx: &Context<Self>) -> AnyElement {
        let level = self.glass_level();
        let slider = div()
            .size_full()
            .px(px(12.))
            .flex()
            .items_center()
            .child(self.slider_el(crate::slider::Which::Glass, true, cx))
            .into_any_element();
        let words = if level == 0 {
            tr("settings.glassOff").to_owned()
        } else {
            format!("{level}%")
        };
        self.set_row(
            &cols(width),
            vec![
                self.look_label(tr("settings.glass")),
                slider,
                self.cell_dim(words),
            ],
        )
        .into_any_element()
    }

    /// The Glass slider moved: the level, in steps of 5. Each step shows at
    /// once. The setting is saved when the control stands still.
    pub fn look_slide(&mut self, level: u8, cx: &mut Context<Self>) {
        // The control on the theme's own value is no setting of the person's.
        if level == self.glass_level() {
            return;
        }
        self.glass_set = Some(level);
        let turn = self.ground.moved(level);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_AFTER).await;
            let _ = this.update(cx, |view, cx| {
                if !view.ground.still(turn) {
                    return;
                }
                view.bg(
                    cx,
                    move || skiff_core::config::set_glass(level).map_err(|e| e.to_string()),
                    |this, result, _| this.look_fault(result.err()),
                );
            });
        })
        .detach();
    }

    fn look_fault(&mut self, error: Option<String>) {
        if let Some(e) = error {
            self.error = Some(e);
        }
    }

    /// The reset button above the theme tools clears
    /// every project and session theme, and says how many it cleared.
    pub fn look_theme_band(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let mut acts = Vec::new();
        if let Some(n) = self.themes_cleared {
            acts.push(
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(rgb(t.text_3))
                    .child(tn("settings.themeCleared", n, &[]))
                    .into_any_element(),
            );
        }
        acts.push(
            self.set_btn(
                SharedString::from("themes-reset"),
                tr("settings.resetHostThemes"),
                super::kit::Btn::Std,
                Some(Self::press(cx, |this, _, _, cx| {
                    this.look_reset_themes(cx);
                    cx.notify();
                })),
                cx,
            )
            .into_any_element(),
        );
        self.set_band(tr("settings.appTheme"), "", acts)
    }

    /// Every project and session takes the app theme again.
    fn look_reset_themes(&mut self, cx: &mut Context<Self>) {
        let projects: Vec<String> = self
            .projects
            .iter()
            .filter(|p| p.theme.is_some())
            .map(|p| p.name.clone())
            .collect();
        let sessions: Vec<String> = self
            .screens
            .iter()
            .filter(|s| s.info.theme.is_some())
            .map(|s| s.info.id.clone())
            .collect();
        let (client, rt) = (self.connection.client.clone(), self.rt.clone());
        self.bg(
            cx,
            move || -> Result<usize, String> {
                let mut n = 0;
                for name in &projects {
                    skiff_core::config::set_project_theme(name, None).map_err(|e| e.to_string())?;
                    n += 1;
                }
                for id in &sessions {
                    rt.block_on(client.set_session_theme(id, None))
                        .map_err(|e| e.to_string())?;
                    n += 1;
                }
                Ok(n)
            },
            |this, result, _| match result {
                Ok(n) => {
                    this.themes_cleared = Some(n);
                    this.project_themes.clear();
                    for s in &mut this.screens {
                        s.info.theme = None;
                    }
                    this.send(crate::daemon::Command::Projects);
                }
                Err(e) => this.look_fault(Some(e)),
            },
        );
    }

    /// Handle the Appearance pickers above Avatar finish.
    pub fn look_pick(&mut self, key: &str, value: &str, cx: &mut Context<Self>) -> bool {
        let set = (!value.is_empty()).then(|| value.to_owned());
        match key {
            LANGUAGE => self.save_language(set, cx),
            ZONE => {
                self.time_zone = set.clone();
                timeset::apply(self.time_zone.as_deref(), self.clock.as_deref());
                self.bg(
                    cx,
                    move || {
                        skiff_core::config::set_time_zone(set.as_deref()).map_err(|e| e.to_string())
                    },
                    |this, result, _| this.look_fault(result.err()),
                );
            }
            CLOCK => {
                self.clock = set.clone();
                timeset::apply(self.time_zone.as_deref(), self.clock.as_deref());
                self.bg(
                    cx,
                    move || {
                        skiff_core::config::set_clock(set.as_deref()).map_err(|e| e.to_string())
                    },
                    |this, result, _| this.look_fault(result.err()),
                );
            }
            MENU => {
                self.menu_set = set.clone();
                self.bg(
                    cx,
                    move || {
                        skiff_core::config::set_menu_layout(set.as_deref())
                            .map_err(|e| e.to_string())
                    },
                    |this, result, _| this.look_fault(result.err()),
                );
            }
            _ => return false,
        }
        true
    }

    /// The rows over the Avatar finish row.
    pub fn look_rows(&self, width: f32, cx: &Context<Self>) -> Vec<AnyElement> {
        vec![
            self.look_language_row(width, cx),
            self.look_zone_row(width, cx),
            self.look_clock_row(width, cx),
            self.look_menu_row(width, cx),
        ]
    }

    /// The Glass row, under the App theme band.
    pub fn look_glass(&self, width: f32, cx: &Context<Self>) -> AnyElement {
        self.look_glass_row(width, cx)
    }
}
