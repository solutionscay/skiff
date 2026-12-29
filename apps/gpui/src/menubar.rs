//! The menu bar, the header bar's menu button, the F1 sheet and About
//! Skiff, as `app/commands.ts` and `ui/infoDialogs.ts` make them. The menus
//! list the same commands as the palette; an item that cannot run now is dim.
use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, Point, Stateful, StatefulInteractiveElement, Styled, Window, div, point,
    px, rgb,
};

use crate::{
    Workspace,
    field::{Field, Look},
    tree::rgba_of,
    ui::{CtxMenu, Entry, Item, key_label},
};

/// The field of the F1 sheet's search.
pub const KEYS_SEARCH: &str = "keys.search";
const MENUS: [&str; 4] = ["File", "Edit", "View", "Help"];
/// The commands that start a new block in their menu.
const BREAK_BEFORE: [&str; 10] = [
    "New workspace…",
    "Open closed project",
    "Settings",
    "Copy",
    "Rename session",
    "Command palette",
    "Add pane right…",
    "Next waiting",
    "Focus mode",
    "Bigger text",
];

/// A sheet over the window.
#[derive(Clone, Copy, PartialEq)]
pub enum Info {
    Keys,
    About,
}

/// The menu layout with no setting: the header bar on GNOME, else the menu bar.
pub fn auto_layout() -> &'static str {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    if desktop.to_uppercase().contains("GNOME") {
        "header-bar"
    } else {
        "menu-bar"
    }
}

/// One line of the F1 sheet: its section, what the key does, the key.
type Line = (&'static str, String, String);

impl Workspace {
    /// The items of one menu of the bar. `None`: every menu, each under its name.
    fn bar_entries(&self, only: Option<&str>) -> Vec<Entry> {
        let mut out = Vec::new();
        let mut section = "";
        for (menu, label, key, act, on) in self.commands() {
            if only.is_some_and(|m| m != menu) {
                continue;
            }
            if menu != section {
                section = menu;
                if only.is_none() {
                    out.push(Entry::Head(menu.to_uppercase()));
                }
            } else if BREAK_BEFORE.contains(&label.as_str()) || label == "Leave focus mode" {
                out.push(Entry::Sep);
            }
            out.push(Entry::Item(Item {
                icon: None,
                glyph: false,
                flip: false,
                label,
                hint: key.map(key_label).unwrap_or_default(),
                key: None,
                danger: false,
                disabled: !on,
                act,
            }));
        }
        out
    }

    /// Opens a menu of the bar under its name, or the header bar's whole menu.
    pub fn bar_menu(&mut self, name: &'static str, at: Point<Pixels>) {
        let all = name.is_empty();
        let entries = self.bar_entries((!all).then_some(name));
        let lit = entries
            .iter()
            .position(|e| matches!(e, Entry::Item(i) if !i.disabled))
            .unwrap_or(0);
        self.menu = None;
        self.ctx = Some(CtxMenu {
            title: if all {
                "Skiff".to_owned()
            } else {
                name.to_owned()
            },
            entries,
            at,
            lit,
            pc: self.project_color(None),
            ..Default::default()
        });
    }

    /// The menu bar: File, Edit, View and Help over the top bar.
    pub fn menu_bar(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        div()
            .id("menu-bar")
            .h(px(28.))
            .flex_none()
            .flex()
            .items_center()
            .px(px(8.))
            .bg(self.panel(t.frame))
            .border_b_1()
            .border_color(rgb(t.rule))
            .text_size(px(13.))
            .text_color(rgb(t.text_2))
            .children(MENUS.iter().enumerate().map(|(n, name)| {
                let name: &'static str = name;
                div()
                    .id(("bar-menu", n))
                    .h_full()
                    .flex()
                    .items_center()
                    .px(px(10.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(|s| s.bg(t.btn_fill()).text_color(rgb(t.text)))
                    .child(name)
                    .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                        // Under the bar, at the pointer's place along it.
                        let at = point(e.position().x - px(20.), px(28.));
                        this.bar_menu(name, at);
                        cx.notify();
                    }))
            }))
            .into_any_element()
    }

    /// The header bar's menu button, in the top bar: every menu in one list.
    pub fn menu_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.tokens;
        crate::ui::bar_button("open-menu", "menu", t.text_3, t.btn_fill()).on_click(cx.listener(
            |this, e: &ClickEvent, _, cx| {
                this.bar_menu("", e.position());
                cx.notify();
            },
        ))
    }

    // ---- The F1 sheet and About ----

    pub fn open_info(&mut self, what: Info) {
        self.menu = None;
        self.ctx = None;
        self.palette = None;
        self.info = Some(what);
        if what == Info::Keys {
            self.input_open(KEYS_SEARCH, Field::new(""));
        }
    }

    pub fn close_info(&mut self) {
        self.info = None;
        self.inputs_clear(KEYS_SEARCH);
    }

    /// The keys this client has, in the sheet's order: the keymap's actions, then the fixed keys.
    fn shortcut_lines(&self) -> Vec<Line> {
        let name = self.main_name.clone();
        let k = |key: &'static str| key_label(key);
        let mut out: Vec<Line> = vec![
            ("File", "New session in the highlighted worktree, as its + does".into(), k("t")),
            ("File", "New worktree in the highlighted project".into(), k("n")),
            ("File", "Add project".into(), k("o")),
            ("File", "Settings".into(), k(",")),
            ("File", "Quit Skiff. Sessions keep running in skiffd".into(), k("q")),
            ("Edit", "Copy the terminal selection. In Settings, the selected text in the field".into(), k("c")),
            ("Edit", "Paste into the terminal. In Settings, into the field. A one-line field gets one line".into(), k("v")),
            ("Edit", "Rename the session, or the group or session row in the list".into(), k("r")),
            ("Edit", "End the highlighted session, or the focused pane's session. On a group row, kill all its sessions. It asks first".into(), k("k")),
            ("Project", "Menu for the highlighted row: project, group or session".into(), k("m")),
            ("Project", "Open the project's folder in the file manager".into(), k("z")),
            ("Project", "Copy the project's path".into(), k("y")),
            ("Project", "Set the project's color".into(), k("i")),
            ("Project", "Show or hide the project's changes in the list".into(), k("g")),
            ("Project", "Show or hide the project's files in the list".into(), k("h")),
            ("Project", "On a file or change row: go into its preview".into(), "Enter".into()),
            ("Project", "On a file or change row: open the file as Settings › Open with says".into(), "Shift+Enter".into()),
            ("Project", "Close the preview. The row stays highlighted".into(), "Esc".into()),
            ("View", "Command palette".into(), k("p")),
            ("View", "Add pane right".into(), k("d")),
            ("View", "Add pane below".into(), k("s")),
            ("View", "Take the session out of its group: the focused pane, or the session row in the list. It stays selected. Sessions keep running".into(), k("w")),
            ("View", "Next waiting session".into(), k("j")),
            ("View", format!("{name}, the Skiff agent: show its pane. With none running, start it in its folder"), k("l")),
            ("View", format!("Switch the side panel between the tree and the Skippers list. The list shows {name} and every Skipper"), crate::keys::label_of("sidebar-view")),
            ("View", "Back to the last session".into(), k("b")),
            ("View", "Next row in the list: worktree, group or session. In Settings, the next section".into(), k("down")),
            ("View", "Previous row in the list. In Settings, the previous section".into(), k("up")),
            ("View", "To the current project's row in the list. The panes stay".into(), "Ctrl+Shift+Left".into()),
            ("View", "From a project row back to the session on screen".into(), "Ctrl+Shift+Right".into()),
            ("View", "To the project's main worktree in the list, from any row".into(), k("home")),
            ("View", "Focus the pane to the left".into(), crate::keys::label_of("focus-left")),
            ("View", "Focus the pane to the right".into(), crate::keys::label_of("focus-right")),
            ("View", "Focus the pane above".into(), crate::keys::label_of("focus-up")),
            ("View", "Focus the pane below".into(), crate::keys::label_of("focus-down")),
            ("View", "Focus mode: hide the list and bars. On a session or group row. From maximize it shows the view's panes again".into(), k("e")),
            ("View", "Maximize the focused pane, and hide the rest. On a session row only. Press again to go back".into(), k("enter")),
            ("View", "Bigger text. On a session, its pane only".into(), k("=")),
            ("View", "Smaller text. On a session, its pane only".into(), k("-")),
            ("View", "Reset text size. On a session, its pane goes back to the app size".into(), k("0")),
            ("View", "Bigger app text: every terminal".into(), crate::keys::label_of("app-font-bigger")),
            ("View", "Smaller app text".into(), crate::keys::label_of("app-font-smaller")),
            ("View", "Reset app text size".into(), crate::keys::label_of("app-font-reset")),
            ("Help", "Next region: session list, terminal".into(), crate::keys::label_of("region-next")),
            ("Help", "Previous region".into(), "Shift+F6".into()),
            ("Help", "This sheet".into(), crate::keys::label_of("shortcuts")),
        ];
        let fixed: [(&'static str, &str, &str); 12] = [
            (
                "Projects",
                "Project 1 through 9, counted down the list: its Skipper, else its first pane",
                "Ctrl+Shift+1…9",
            ),
            (
                "Session list",
                "Open or fold the focused project",
                "Enter / Space / ← / →",
            ),
            ("Session list", "Open the focused session or group", "Enter"),
            ("Session list", "Rename the focused session or group", "F2"),
            (
                "Session list",
                "End a session or remove a group",
                "Delete / Backspace",
            ),
            ("Session list", "Open the row menu", "Menu / Shift+F10"),
            ("Settings", "Change the section", "Ctrl+Shift+↑ / ↓"),
            (
                "Settings",
                "Move between fields in a section",
                "Tab / Shift+Tab",
            ),
            (
                "Settings",
                "Cut or select all in a text field",
                "Ctrl+X / Ctrl+A",
            ),
            ("Empty pane", "Start the choice with that number", "1…9"),
            (
                "Menus",
                "Move, pick, close. A key that an item shows picks that item",
                "↑ / ↓ / Enter / Esc",
            ),
            ("Command palette", "Move, run, close", "↑ / ↓ / Enter / Esc"),
        ];
        out.extend(
            fixed
                .into_iter()
                .map(|(s, what, key)| (s, what.to_owned(), key.to_owned())),
        );
        out
    }

    /// A key while a sheet is open. False: the key types a character into the search.
    pub fn info_key(&mut self, key: &str) -> bool {
        match key {
            "escape" | "f1" => self.close_info(),
            _ => return false,
        }
        true
    }

    pub fn info_view(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.tokens;
        let what = self.info?;
        let title = if what == Info::Keys {
            "Keyboard shortcuts"
        } else {
            "About Skiff"
        };
        let head = div()
            .h(px(56.))
            .flex_none()
            .flex()
            .items_center()
            .px(px(20.))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                div()
                    .flex_1()
                    .text_size(px(16.))
                    .font_weight(FontWeight::BOLD)
                    .child(title),
            )
            .child(
                div()
                    .id("info-x")
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(t.rule_strong))
                    .font_family("JetBrains Mono")
                    .text_size(px(11.))
                    .text_color(rgb(t.text_2))
                    .cursor_pointer()
                    .hover(|s| s.border_color(rgb(t.text_3)).text_color(rgb(t.text)))
                    .child("Esc")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_info();
                        cx.notify();
                    })),
            );
        let row = |what: String, value: AnyElement| {
            div()
                .min_h(px(32.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(16.))
                .px(px(20.))
                .py(px(6.))
                .border_b_1()
                .border_color(rgb(t.rule))
                .text_size(px(13.))
                .text_color(rgb(t.text_2))
                .child(div().flex_1().min_w(px(64.)).child(what))
                .child(value)
        };
        let kbd = |key: String| {
            div()
                .flex_none()
                .px(px(6.))
                .py(px(2.))
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(t.rule_strong))
                .font_family("JetBrains Mono")
                .text_size(px(11.))
                .text_color(rgb(t.text_2))
                .child(key)
                .into_any_element()
        };
        let mut body = div().id("info-body").flex().flex_col().overflow_y_scroll();
        match what {
            Info::Keys => {
                let query = self.input_text(KEYS_SEARCH).trim().to_lowercase();
                let look = Look {
                    mono: false,
                    size: 13.,
                    medium: false,
                };
                body = body.child(
                    div()
                        .h(px(32.))
                        .flex_none()
                        .mx(px(20.))
                        .my(px(16.))
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .bg(rgba_of(t.text, 0.06))
                        .child(self.input_el(
                            KEYS_SEARCH,
                            look,
                            t.text,
                            "Find a shortcut",
                            window,
                            cx,
                        )),
                );
                let mut section = "";
                let mut any = false;
                for (sec, what, key) in self.shortcut_lines() {
                    if !format!("{sec} {what} {key}")
                        .to_lowercase()
                        .contains(&query)
                    {
                        continue;
                    }
                    any = true;
                    if sec != section {
                        section = sec;
                        body = body.child(
                            div()
                                .h(px(32.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .px(px(20.))
                                .bg(rgb(t.bg_deep))
                                .border_b_1()
                                .border_color(rgb(t.rule))
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(t.text_3))
                                .child(sec.to_uppercase()),
                        );
                    }
                    body = body.child(row(what, kbd(key)));
                }
                if !any {
                    body = body.child(
                        div()
                            .p(px(20.))
                            .text_size(px(13.))
                            .text_color(rgb(t.text_dim))
                            .child("No shortcuts match."),
                    );
                }
            }
            Info::About => {
                let value = |text: String| {
                    div()
                        .flex_shrink(1.)
                        .min_w_0()
                        .truncate()
                        .font_family("JetBrains Mono")
                        .text_size(px(12.))
                        .text_color(rgb(t.text))
                        .child(text)
                        .into_any_element()
                };
                body = body
                    .child(row(
                        "App".into(),
                        value(skiff_client::skipper::CLI_VERSION.to_owned()),
                    ))
                    .child(row("skiffd".into(), value(self.connection.version.clone())))
                    .child(row("Socket".into(), value(self.socket.clone())));
                if let Some(pid) = self.connection.client.daemon_pid {
                    body = body.child(row("Pid".into(), value(pid.to_string())));
                }
                body = body.child(row(
                    "Config".into(),
                    value(skiff_core::config::config_path().display().to_string()),
                ));
            }
        }
        let room = (f32::from(window.viewport_size().height) - 64.).max(200.);
        Some(
            div()
                .id("info-overlay")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(t.scrim())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.close_info();
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("info-panel")
                        .w(px(560.))
                        .max_h(px(room))
                        .flex()
                        .flex_col()
                        .rounded(px(8.))
                        .overflow_hidden()
                        .bg(rgb(t.bg_panel))
                        .border_1()
                        .border_color(rgb(t.rule_strong))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(head)
                        .child(body),
                )
                .into_any_element(),
        )
    }

    /// The row menu of the highlighted row, as the Menu key and Ctrl+Shift+M open it.
    pub fn row_menu_key(&mut self) {
        let Some(row) = self.current.clone() else {
            return;
        };
        let at = point(px(36.), px(200.));
        if let Some(name) = row.strip_prefix("project:") {
            self.project_menu(&name.to_owned(), at);
        } else if let Some((project, path)) = self.projects.iter().find_map(|p| {
            p.worktrees
                .iter()
                .find(|w| w.path == std::path::Path::new(&row))
                .map(|w| (p.name.clone(), w.path.clone()))
        }) {
            self.worktree_menu(&project, &path, at);
        } else if let Some(id) = row.strip_prefix("session:") {
            self.row_menu(&id.to_owned(), at);
        } else if let Some(gid) = row.strip_prefix("group:") {
            self.group_menu(&gid.to_owned(), at);
        }
    }
}
