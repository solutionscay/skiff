//! The rows of Settings › Appearance over the theme grid, as
//! `appearance/settingsLanguage.ts` draws them: Time zone, Clock, Menu and
//! Glass. Each pick is saved in `client.toml` and shows at once, but for
//! Menu, which the window reads when it opens.
use gpui::{
    AnyElement, Bounds, ClickEvent, Context, FontWeight, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, ParentElement, Pixels, Point, SharedString,
    StatefulInteractiveElement, Styled, canvas, div, prelude::FluentBuilder, px, rgb, svg,
};

use super::kit::Col;
use crate::{
    Workspace, icons, timeset,
    ui::{Act, CtxMenu, Entry, Item},
};

pub const ZONE: &str = "set.appearance.zone";
pub const CLOCK: &str = "set.appearance.clock";
pub const MENU: &str = "set.appearance.menu";

/// A label, a control, and a cell for what the control adds.
const COLS: [Col; 3] = [Col::W(200.), Col::Grow, Col::W(380.)];

/// The words of a menu layout.
fn layout_words(layout: &str) -> &'static str {
    if layout == "header-bar" {
        "Header bar"
    } else {
        "Menu bar"
    }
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

    /// The Time zone row: Auto (the system's), then each zone with its offset. Type to filter.
    fn look_zone_row(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let auto = format!("Auto ({})", timeset::system_zone());
        let chosen = self.time_zone.clone().filter(|z| timeset::valid(z));
        let shown = chosen.clone().unwrap_or_else(|| auto.clone());
        let live = self.live();
        let control = div()
            .id("pick-zone")
            .size_full()
            .p(px(4.))
            .child(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .pl(px(12.))
                    .pr(px(11.))
                    .rounded(px(6.))
                    .text_size(px(13.))
                    .when(!live, |d| d.hover(|s| s.bg(t.btn_fill())))
                    .child(div().min_w_0().truncate().child(shown))
                    .when(!live, |d| {
                        d.child(
                            svg()
                                .path(icons::path("pick"))
                                .w(px(10.))
                                .h(px(5.))
                                .flex_none()
                                .text_color(rgb(t.text_3)),
                        )
                    }),
            )
            .when(!live, |d| {
                d.cursor_pointer()
                    .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                        this.look_zone_menu(e.position());
                        cx.notify();
                    }))
            })
            .into_any_element();
        self.set_row(
            &COLS,
            vec![self.look_label("Time zone"), control, self.cell_none()],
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
                format!("Auto ({})", timeset::system_zone()),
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
            title: "Time zone".into(),
            entries,
            at,
            lit,
            pc: self.project_color(None),
            filter: true,
            query: String::new(),
        });
    }

    /// The Clock row: Auto (the app language's), 24-hour or 12-hour.
    fn look_clock_row(&self, cx: &Context<Self>) -> AnyElement {
        let options = vec![
            (String::new(), "Auto (12-hour)".to_owned()),
            ("24".to_owned(), "24-hour".to_owned()),
            ("12".to_owned(), "12-hour".to_owned()),
        ];
        let now = self.clock.clone().unwrap_or_default();
        let shown = options
            .iter()
            .find(|o| o.0 == now)
            .map_or("Auto (12-hour)", |o| o.1.as_str())
            .to_owned();
        let control = if self.live() {
            self.cell_text(shown)
        } else {
            self.set_picker(CLOCK, &shown, false, options, &now, cx)
        };
        self.set_row(
            &COLS,
            vec![self.look_label("Clock"), control, self.cell_none()],
        )
        .into_any_element()
    }

    /// The Menu row: the header bar or the menu bar. The window takes it when it opens.
    fn look_menu_row(&self, cx: &Context<Self>) -> AnyElement {
        let auto = crate::menubar::auto_layout();
        let auto_words = if auto == "header-bar" {
            "Auto (header bar)"
        } else {
            "Auto (menu bar)"
        };
        let options = vec![
            (String::new(), auto_words.to_owned()),
            (
                "header-bar".to_owned(),
                layout_words("header-bar").to_owned(),
            ),
            ("menu-bar".to_owned(), layout_words("menu-bar").to_owned()),
        ];
        let now = self.menu_set.clone().unwrap_or_default();
        let shown = options
            .iter()
            .find(|o| o.0 == now)
            .map_or(auto_words, |o| o.1.as_str())
            .to_owned();
        let control = if self.live() {
            self.cell_text(shown)
        } else {
            self.set_picker(MENU, &shown, false, options, &now, cx)
        };
        let wanted = self.menu_set.clone().unwrap_or_else(|| auto.to_owned());
        let pending = if wanted != self.menu_now {
            self.cell_dim("On restart")
        } else {
            self.cell_none()
        };
        self.set_row(&COLS, vec![self.look_label("Menu"), control, pending])
            .into_any_element()
    }

    /// The Glass row: a slider from 0 to 100 in steps of 5, and its value.
    fn look_glass_row(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let level = self.glass_level();
        let view = cx.entity();
        let live = self.live();
        let slider = div()
            .id("glass-slider")
            .relative()
            .size_full()
            .px(px(12.))
            .flex()
            .items_center()
            .when(!live, |d| d.cursor_pointer())
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(14.))
                    .flex()
                    .items_center()
                    .child(
                        // Where the track stands, for the pointer.
                        canvas(
                            move |bounds: Bounds<Pixels>, _, cx| {
                                view.update(cx, |this, _| this.slider_at = Some(bounds));
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .child(div().w_full().h(px(3.)).bg(rgb(t.rule_strong)))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left(gpui::relative(f32::from(level) / 100.))
                            .ml(px(-7. * f32::from(level) / 100. * 2.))
                            .size(px(14.))
                            .rounded(px(7.))
                            .border_2()
                            .border_color(rgb(t.bg_panel))
                            .bg(rgb(t.working)),
                    ),
            )
            .when(!live, |d| {
                d.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, e: &MouseDownEvent, _, cx| {
                        this.slider_drag = true;
                        this.look_slide(e.position, cx);
                        cx.notify();
                    }),
                )
            })
            .into_any_element();
        let words = if level == 0 {
            "Off".to_owned()
        } else {
            format!("{level}%")
        };
        self.set_row(
            &COLS,
            vec![self.look_label("Glass"), slider, self.cell_dim(words)],
        )
        .into_any_element()
    }

    /// The pointer on the Glass slider: the level under it, in steps of 5.
    pub fn look_slide(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(track) = self.slider_at else { return };
        let part = f32::from(at.x - track.origin.x) / f32::from(track.size.width).max(1.);
        let level = ((part.clamp(0., 1.) * 20.).round() * 5.) as u8;
        if self.glass_set == Some(level) {
            return;
        }
        self.glass_set = Some(level);
        self.ground.borrow_mut().take();
        self.bg(
            cx,
            move || skiff_core::config::set_glass(level).map_err(|e| e.to_string()),
            |this, result, _| this.look_fault(result.err()),
        );
    }

    fn look_fault(&mut self, error: Option<String>) {
        if let Some(e) = error {
            self.error = Some(e);
        }
    }

    /// The band over the theme tools: "Apply app theme to workspace" clears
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
                    .child(format!(
                        "{n} override{} cleared",
                        if n == 1 { "" } else { "s" }
                    ))
                    .into_any_element(),
            );
        }
        if !self.live() {
            acts.push(
                self.set_btn(
                    SharedString::from("themes-reset"),
                    "Apply app theme to workspace",
                    super::kit::Btn::Std,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.look_reset_themes(cx);
                    cx.notify();
                }))
                .into_any_element(),
            );
        }
        self.set_band("App theme", "", acts)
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

    /// A pick in the Time zone, Clock or Menu picker. True: the key is one of them.
    pub fn look_pick(&mut self, key: &str, value: &str, cx: &mut Context<Self>) -> bool {
        if self.live() {
            return matches!(key, ZONE | CLOCK | MENU);
        }
        let set = (!value.is_empty()).then(|| value.to_owned());
        match key {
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
    pub fn look_rows(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        vec![
            self.look_zone_row(cx),
            self.look_clock_row(cx),
            self.look_menu_row(cx),
        ]
    }

    /// The Glass row, under the App theme band.
    pub fn look_glass(&self, cx: &Context<Self>) -> AnyElement {
        self.look_glass_row(cx)
    }
}
