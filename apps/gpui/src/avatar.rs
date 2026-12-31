//! Avatar…, as `setAvatarDialog` of `workspace/skipperFace.ts` does it: twelve
//! generated faces, then the twelve color swatches, then Shuffle, Custom
//! color… and Reset color. A press on a face picks it and closes. Shuffle
//! draws twelve more. A press on a swatch sets the color and stays open, so
//! the faces show it. Custom color… opens the color picker over the dialog.
//! Reset color goes back to the theme's swatch. Esc, the Esc button and a
//! press outside close. The row or the terminal that had the keys has them
//! again after it closes.
//!
//! The dialog is the Host's that showed when it opened. This computer's own
//! choice goes to the Skipper's folder (`avatar.toml`). A remote Host's
//! choice stays on this computer, in the client's own store: nothing is
//! written on the remote Host.
use crate::i18n;
use std::{cell::RefCell, collections::HashMap, path::Path};

use anyhow::Context as _;
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, FontWeight, InteractiveElement, IntoElement,
    MouseButton, ParentElement, RenderOnce, SharedString, StatefulInteractiveElement, Styled,
    Window,
    base::{Button, ColorSwatch, Dialog, DialogPopup, DialogTitle},
    div,
    prelude::FluentBuilder,
    px, rgb,
};
use skiff_client::skipper;

use crate::{
    Workspace,
    daemon::Command,
    face::{self, AVATAR_SWATCHES, motion},
    prompt::{dialog_backdrop, stop, stop_with_keys},
    theme::Tokens,
    tree::rgba_of,
};

/// A face and the picked color. No color: the theme's swatch.
pub type Choice = (u32, Option<String>);

/// The dialog itself, the Esc button, a face and a swatch by their place,
/// and the three actions.
const HOST: &str = "avatar";
const CLOSE: &str = "avatar.x";
const FACE: &str = "avatar.face:";
const SWATCH: &str = "avatar.swatch:";
const SHUFFLE: &str = "avatar.shuffle";
const CUSTOM: &str = "avatar.custom";
const RESET: &str = "avatar.reset";
/// `.av-panel`: the dialog's width.
const WIDTH: f32 = 384.;
/// The choices for the Skippers of remote Hosts, in the client's store.
const STORE: &str = "skiff.skippers.avatars";

/// The open dialog.
pub struct Pick {
    /// A project's name or `fleet:<name>`.
    scope: String,
    /// The Skipper's shown name, for the title.
    name: String,
    /// The Host that showed when the dialog opened. `None`: this computer.
    host: Option<String>,
    /// The color of the theme the Skipper's pane wears, from the start.
    theme: String,
    /// The face the Skipper had when the dialog opened.
    now: u32,
    /// The twelve faces on screen are `base + 1` to `base + 12`.
    base: u32,
    error: Option<String>,
    /// The stop that takes the keys when no stop of the dialog has them.
    first: String,
}

/// What a press saves.
enum Save {
    Face(u32),
    Color(Option<String>),
}

thread_local! {
    /// The remote Hosts' choices, read once.
    static REMOTE: RefCell<Option<HashMap<String, Choice>>> = const { RefCell::new(None) };
}

fn remote_key(host: &str, scope: &str) -> String {
    serde_json::json!([host, scope]).to_string()
}

fn remote<T>(f: impl FnOnce(&mut HashMap<String, Choice>) -> T) -> T {
    REMOTE.with_borrow_mut(|all| {
        f(all.get_or_insert_with(|| {
            let text = crate::store::get(STORE).unwrap_or_default();
            let stored: HashMap<String, serde_json::Value> =
                serde_json::from_str(&text).unwrap_or_default();
            stored
                .into_iter()
                .filter_map(|(key, v)| {
                    let seed = u32::try_from(v.get("seed")?.as_u64()?).ok()?;
                    let color = v.get("color").and_then(|c| c.as_str()).and_then(hex_color);
                    (seed > 0).then_some((key, (seed, color)))
                })
                .collect()
        }))
    })
}

fn remote_set(host: &str, scope: &str, choice: Choice) {
    let text = remote(|all| {
        all.insert(remote_key(host, scope), choice);
        let stored: serde_json::Map<String, serde_json::Value> = all
            .iter()
            .map(|(key, (seed, color))| {
                (
                    key.clone(),
                    serde_json::json!({ "seed": seed, "color": color }),
                )
            })
            .collect();
        serde_json::Value::Object(stored).to_string()
    });
    crate::store::set(STORE, Some(&text));
}

/// `#rrggbb`, in lower case, else `None`.
fn hex_color(c: &str) -> Option<String> {
    (c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| c.to_ascii_lowercase())
}

/// The seed and the picked color of a Skipper's folder.
fn read_avatar(dir: &Path) -> Option<Choice> {
    let text = std::fs::read_to_string(dir.join(skipper::AVATAR_FILE)).ok()?;
    let doc = text.parse::<toml_edit::DocumentMut>().ok()?;
    let seed = doc
        .get("avatar")?
        .as_str()?
        .strip_prefix("gen:")?
        .parse()
        .ok()?;
    let color = doc
        .get("color")
        .and_then(|c| c.as_str())
        .and_then(hex_color);
    Some((seed, color))
}

/// A random generated avatar, 1 to 9999, for a Skipper with no face yet.
fn random_seed(scope: &str) -> u32 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write(scope.as_bytes());
    1 + (h.finish() % 9999) as u32
}

/// Writes the choice to the Skipper's folder on this computer, as
/// `set_skipper_avatar` and `set_skipper_avatar_color` of the desktop app
/// do: a new face keeps the color, and a new color keeps the face.
fn write_choice(scope: &str, save: Save) -> anyhow::Result<Choice> {
    let cfg = skiff_core::config::load()?;
    let dir = match scope.strip_prefix("fleet:") {
        Some(fleet) => skipper::fleet_folder(&cfg, fleet)?,
        None => skipper::project_folder(&cfg, scope)?,
    };
    skiff_core::private_file::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    let old = read_avatar(&dir);
    let (seed, color) = match save {
        Save::Face(seed) => (seed, old.and_then(|o| o.1)),
        Save::Color(color) => {
            let color = match color {
                None => None,
                Some(c) => {
                    Some(hex_color(&c).with_context(|| format!("{}: {c}", i18n::local("not a #rrggbb color", "no es un color #rrggbb", "不是 #rrggbb 颜色")))?)
                }
            };
            (old.map_or_else(|| random_seed(scope), |o| o.0), color)
        }
    };
    let line = color
        .as_ref()
        .map(|c| format!("color = \"{c}\"\n"))
        .unwrap_or_default();
    let file = dir.join(skipper::AVATAR_FILE);
    skiff_core::private_file::write(&file, format!("avatar = \"gen:{seed}\"\n{line}"))
        .with_context(|| format!("{} {}", i18n::local("write", "escribir", "写入"), file.display()))?;
    Ok((seed, color))
}

/// The dialog over the Kit's `Dialog`: the ground and the panel.
#[derive(IntoElement)]
struct Panel {
    view: Entity<Workspace>,
    focus: FocusHandle,
    t: Tokens,
    title: String,
    content: Vec<AnyElement>,
    /// The stop that takes the keys when the dialog has none.
    first: String,
    /// The color picker is over the dialog and has the keys.
    under: bool,
}

impl RenderOnce for Panel {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = self.t;
        let room = window.viewport_size();
        let top = self.view.read(cx).dialog_top();
        // The dialog opened, or the control with the keys went.
        if !self.under && !self.focus.contains_focused(window, cx) {
            window.focus(&stop(&self.first, cx), cx);
        }
        let close = |view: &Entity<Workspace>| {
            let view = view.clone();
            move |cx: &mut App| {
                view.update(cx, |this, cx| {
                    this.close_avatar();
                    cx.notify();
                });
            }
        };
        let escape = close(&self.view);
        let ground = close(&self.view);
        let enter = self.view.clone();
        Dialog::new(cx)
            .pt(top)
            .focus_handle(self.focus)
            .accessibility_label(self.title)
            // The app closes the dialog.
            .on_cancel(move |_, _, cx| {
                escape(cx);
                false
            })
            // Enter presses the control with the keys.
            .on_ok(move |_, window, cx| {
                enter.update(cx, |this, cx| {
                    this.avatar_enter(window, cx);
                    cx.notify();
                });
                false
            })
            .backdrop(
                dialog_backdrop(top, t)
                    .child(
                        // What is under the dialog takes no pointer. A press here closes.
                        div()
                            .id("avatar-ground")
                            .absolute()
                            .size_full()
                            .occlude()
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                cx.stop_propagation();
                                ground(cx);
                            }),
                    ),
            )
            .popup(
                DialogPopup::new()
                    .w(px(WIDTH))
                    .max_w(room.width - px(32.))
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
    /// The face of `scope` on `host`: its choice, else on a remote Host a
    /// seed from the Host and the scope. `None`: this computer.
    pub(crate) fn avatar_on(&self, host: Option<&str>, scope: &str) -> Option<Choice> {
        let Some(host) = host else {
            return self.avatars.get(scope).cloned();
        };
        if scope.is_empty() {
            return None;
        }
        let stored = remote(|all| all.get(&remote_key(host, scope)).cloned());
        Some(stored.unwrap_or_else(|| (1 + face::hash(&format!("{host}\0{scope}")) % 9999, None)))
    }

    /// The face of `scope` on the Host that shows. "" is the Admiral.
    pub(crate) fn avatar_choice(&self, scope: &str) -> Option<Choice> {
        self.avatar_on(self.hosts.shown.as_deref(), scope)
    }

    /// A Skipper's shown name: "skiff Skipper", "Tools fleet Skipper".
    pub(crate) fn avatar_name(&self, scope: &str) -> String {
        match scope.strip_prefix("fleet:") {
            Some(fleet) => i18n::fill(i18n::tr("skipper.avatarFleet"), &[("scope", &fleet.to_string()), ("skipper", &(self.skipper_word).to_string())]),
            None => format!("{scope} {}", self.skipper_word),
        }
    }

    /// Opens the dialog for a project's name or `fleet:<name>`.
    pub(crate) fn open_avatar(&mut self, scope: String, name: String) {
        self.ctx = None;
        let now = self.avatar_choice(&scope).map_or(1, |c| c.0).max(1);
        let base = (now - 1) / 12 * 12;
        self.avatar = Some(Pick {
            theme: self.face_theme(Some(&scope)).to_owned(),
            host: self.hosts.shown.clone(),
            first: format!("{FACE}{}", now - base - 1),
            scope,
            name,
            now,
            base,
            error: None,
        });
    }

    /// The dialog goes. The keys go back to what had them.
    pub(crate) fn close_avatar(&mut self) {
        self.avatar = None;
    }

    /// The Skipper's choice now, on the dialog's Host.
    fn avatar_now(&self, p: &Pick) -> Option<Choice> {
        self.avatar_on(p.host.as_deref(), &p.scope)
    }

    /// The color the faces of the dialog show.
    fn avatar_paint(&self, p: &Pick) -> String {
        let own = self.avatar_now(p).and_then(|c| c.1);
        face::avatar_color(&p.scope, own.as_deref(), Some(&p.theme))
    }

    /// Saves a face or a color. A face closes the dialog when it is saved.
    /// A color stays, and the faces show it. `picker`: the color came from
    /// the color picker, which closes when the color is saved and shows the
    /// fault when it is not.
    fn avatar_save(&mut self, save: Save, picker: bool, cx: &mut Context<Self>) {
        let Some(p) = &self.avatar else { return };
        let (scope, host) = (p.scope.clone(), p.host.clone());
        let face = matches!(save, Save::Face(_));
        let done = move |this: &mut Self, result: Result<Choice, String>| match result {
            Ok(choice) => {
                if host.is_none() {
                    this.avatars.insert(scope, choice);
                    this.send(Command::Projects);
                }
                this.faces.borrow_mut().clear();
                if face {
                    this.close_avatar();
                } else if picker {
                    this.close_color();
                }
            }
            Err(e) if picker => {
                if let Some(c) = &mut this.color {
                    c.error = Some(e);
                }
            }
            Err(e) => {
                if let Some(p) = &mut this.avatar {
                    p.error = Some(e);
                }
            }
        };
        // A remote Host's choice stays on this computer.
        if let Some(host) = &p.host {
            let old = self.avatar_now(p).unwrap_or((p.now, None));
            let next = match save {
                Save::Face(seed) => (seed, old.1),
                Save::Color(color) => (old.0, color.as_deref().and_then(hex_color)),
            };
            remote_set(host, &p.scope, next.clone());
            return done(self, Ok(next));
        }
        let scope = p.scope.clone();
        self.bg(
            cx,
            move || write_choice(&scope, save).map_err(|e| format!("{e:#}")),
            move |this, result, _| done(this, result),
        );
    }

    /// The color picker's Set color, for the avatar.
    pub(crate) fn avatar_custom(&mut self, hex: String, cx: &mut Context<Self>) {
        self.avatar_save(Save::Color(Some(hex)), true, cx);
    }

    /// A press on the control `name`, or Enter or Space on it.
    fn avatar_press(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(base) = self.avatar.as_ref().map(|p| p.base) else {
            return;
        };
        // The stop takes the keys, and has them again if it loses them.
        let keys_to =
            |this: &mut Self, name: String, window: &mut Window, cx: &mut Context<Self>| {
                stop(&name, cx).focus(window, cx);
                if let Some(p) = &mut this.avatar {
                    p.first = name;
                }
            };
        if name == CLOSE {
            self.close_avatar();
        } else if let Some(i) = name.strip_prefix(FACE).and_then(|i| i.parse::<u32>().ok()) {
            self.avatar_save(Save::Face(base + i + 1), false, cx);
        } else if let Some(color) = name
            .strip_prefix(SWATCH)
            .and_then(|i| AVATAR_SWATCHES.get(i.parse::<usize>().ok()?))
        {
            // The keys stay on the swatch.
            keys_to(self, name.to_owned(), window, cx);
            self.avatar_save(Save::Color(Some((*color).to_owned())), false, cx);
        } else if name == SHUFFLE {
            // Twelve more, and the keys go to the first of them.
            if let Some(p) = &mut self.avatar {
                p.base += 12;
            }
            keys_to(self, format!("{FACE}0"), window, cx);
        } else if name == CUSTOM {
            // The keys come back here when the picker closes.
            let Some(p) = &mut self.avatar else { return };
            p.first = CUSTOM.to_owned();
            let title = i18n::arg("avatar.colorTitle", "name", &p.name);
            let start = self.avatar.as_ref().map(|p| self.avatar_paint(p));
            self.open_avatar_color(title, start.as_deref().unwrap_or_default());
        } else if name == RESET {
            keys_to(self, format!("{SWATCH}0"), window, cx);
            self.avatar_save(Save::Color(None), false, cx);
        }
    }

    /// Enter: the control with the keys is pressed. The Kit's dialog takes
    /// Enter before a control has it, and sends it here.
    fn avatar_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(name) = stop_with_keys(window) {
            self.avatar_press(&name, window, cx);
        }
    }

    /// A key that came to the window while the dialog is open. The Kit
    /// takes Tab, Enter, Space and Escape from a control before that.
    pub(crate) fn avatar_key(&mut self, key: &str) {
        if key == "escape" {
            self.close_avatar();
        }
    }

    /// All cells draw their rules and focus line inside the click area.
    fn avatar_stop<E: Styled + ParentElement + IntoElement>(
        &self,
        control: E,
        handle: &FocusHandle,
        (left, top): (bool, bool),
        window: &Window,
    ) -> E {
        let t = self.tokens;
        let ring =
            window.last_input_was_keyboard() && self.color.is_none() && handle.is_focused(window);
        control
            .relative()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            // The rules are in the control's box, as a CSS border is, so the
            // focus line covers them.
            .when(left, |b| {
                b.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(1.))
                        .bg(rgb(t.rule)),
                )
            })
            .when(top, |b| {
                b.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .right_0()
                        .h(px(1.))
                        .bg(rgb(t.rule)),
                )
            })
            .when(ring, |b| {
                b.child(
                    div()
                        .absolute()
                        .inset_0()
                        .border_1()
                        .border_color(rgb(t.text_3)),
                )
            })
    }

    pub fn avatar_view(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let p = self.avatar.as_ref()?;
        let t = self.tokens;
        let title = i18n::arg("skipper.avatarTitle", "name", &p.name);
        let group = SharedString::from("avatar-x:hover");
        // `.tc-head`: the title, then the Esc button over the head's full height.
        let head = div()
            .h(px(56.))
            .flex_none()
            .flex()
            .items_center()
            .pl(px(20.))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                DialogTitle::new()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(16.))
                    .font_weight(FontWeight::BOLD)
                    .child(title.clone()),
            )
            .child(
                Button::new(CLOSE)
                    .track_focus(&stop(CLOSE, cx))
                    .accessibility_label(i18n::tr("dialog.close"))
                    .cursor_pointer()
                    .group(group.clone())
                    .h_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(px(19.))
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
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_avatar();
                        cx.notify();
                    })),
            )
            .into_any_element();
        let choice = self.avatar_now(p);
        let own = choice.as_ref().and_then(|c| c.1.clone());
        let paint = self.avatar_paint(p);
        let activate = |name: String| {
            cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                this.avatar_press(&name, window, cx);
                cx.notify();
            })
        };
        // `.av-grid`: twelve faces, six to a row.
        let face = |i: u32| {
            let seed = p.base + i + 1;
            let spec = motion::Spec {
                scope: Some(p.scope.clone()),
                seed: Some(seed),
                color: paint.clone(),
                finish: self.avatar_finish,
                drawn: 32.,
                life: motion::Life::Awake,
            };
            let name = format!("{FACE}{i}");
            let handle = stop(&name, cx);
            let radio =
                crate::controls::dialog_radio(name.clone().into(), seed == p.now, activate(name))
                    .track_focus(&handle)
                    .set_position(i as usize + 1, 12);
            self.avatar_stop(radio, &handle, (i % 6 > 0, i >= 6), window)
                .accessibility_label(i18n::arg("avatar.seed", "seed", &seed))
                .h(px(64.))
                .hover(move |s| s.bg(rgb(t.bg_raised)))
                .child(
                    div()
                        .relative()
                        .size(px(32.))
                        .flex_none()
                        .child(motion::picture(spec, 32.)),
                )
        };
        // `.av-swatches`: the twelve colors. The picked one has its tint.
        let swatch = |i: usize| {
            let c = AVATAR_SWATCHES[i];
            let sw = crate::theme::hex(c).unwrap_or(t.project_default);
            let on = own.as_deref() == Some(c);
            let name = format!("{SWATCH}{i}");
            let handle = stop(&name, cx);
            let press = activate(name.clone());
            let swatch = ColorSwatch::new(SharedString::from(name), rgb(sw).into())
                .track_focus(&handle)
                .on_click(move |_, event, window, cx| press(event, window, cx));
            self.avatar_stop(swatch, &handle, (i % 6 > 0, i >= 6), window)
                .accessibility_label(i18n::arg("avatar.color", "color", &c))
                .selected(on)
                .h(px(40.))
                .map(|b| {
                    if on {
                        b.bg(rgba_of(sw, 0.22))
                    } else {
                        b.hover(move |s| s.bg(rgb(t.bg_raised)))
                    }
                })
                .child(
                    div()
                        .size(px(20.))
                        .flex_none()
                        .rounded(px(crate::theme::SMALL_RADIUS))
                        .bg(rgb(crate::theme::mix(sw, 0x000000, 0.15))),
                )
        };
        let lines = |cells: Vec<AnyElement>| {
            let mut cells = cells.into_iter();
            div()
                .flex_none()
                .flex()
                .flex_col()
                .border_b_1()
                .border_color(rgb(t.rule))
                .child(div().flex().children(cells.by_ref().take(6)))
                .child(div().flex().children(cells))
        };
        let grid = lines((0..12).map(|i| face(i).into_any_element()).collect());
        let swatches = lines((0..12).map(|i| swatch(i).into_any_element()).collect());
        // `.av-acts`: three words across the foot.
        let act = |name: &str, i: usize, word: &'static str, on: bool| {
            let handle = stop(name, cx);
            let button = Button::new(SharedString::from(name.to_owned()))
                .track_focus(&handle)
                .on_click(activate(name.to_owned()));
            let b = self
                .avatar_stop(button, &handle, (i > 0, false), window)
                .h(px(40.))
                .child(word);
            if on {
                b.text_color(rgb(t.text_2))
                    .hover(move |s| s.bg(rgb(t.bg_raised)).text_color(rgb(t.text)))
            } else {
                b.disabled(true)
                    .focusable(false)
                    .cursor_default()
                    .text_color(rgb(t.text_3))
            }
        };
        let acts = div()
            .flex_none()
            .flex()
            .child(act(SHUFFLE, 0, i18n::tr("avatar.shuffle"), true))
            .child(act(CUSTOM, 1, i18n::tr("avatar.customColor"), true))
            .child(act(RESET, 2, i18n::tr("avatar.resetColor"), own.is_some()));
        let mut content = vec![
            head,
            grid.into_any_element(),
            swatches.into_any_element(),
            acts.into_any_element(),
        ];
        if let Some(e) = &p.error {
            let line = self
                .dialog_error(e)
                .id("avatar-error")
                .role(gpui::Role::Alert);
            content.push(line.into_any_element());
        }
        Some(
            Panel {
                view: cx.entity(),
                focus: stop(HOST, cx),
                t,
                title,
                content,
                first: p.first.clone(),
                under: self.color.is_some(),
            }
            .into_any_element(),
        )
    }
}
