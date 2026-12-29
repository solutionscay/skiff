//! The F1 sheet and About Skiff, as `ui/infoDialogs.ts` makes them, and the
//! menu layout. The menus themselves are in `native_menu.rs`.
mod help;
mod latency;
pub use latency::Latency;

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    ScrollHandle, StatefulInteractiveElement, Styled, Window, base::Button, div, phi, point, px,
    rgb,
};

use crate::{Workspace, inputs::Look, keys::label_of, tree::rgba_of};

/// The field of the F1 sheet's search.
pub const KEYS_SEARCH: &str = "keys.search";

/// A sheet over the window.
#[derive(Clone, Copy, PartialEq)]
pub enum Info {
    Keys,
    About,
    Updates,
}

/// The menu layout with no setting: the header bar on GNOME, else the menu bar.
pub fn auto_layout() -> &'static str {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    if cfg!(target_os = "linux") && desktop.split(':').any(|s| s.eq_ignore_ascii_case("gnome")) {
        "header-bar"
    } else {
        "menu-bar"
    }
}

pub fn layout(chosen: Option<&str>) -> &'static str {
    match chosen {
        Some("header-bar") if cfg!(target_os = "linux") => "header-bar",
        Some("menu-bar") => "menu-bar",
        _ => auto_layout(),
    }
}

thread_local! {
    /// The scroll of the sheet's body, under the Kit's scrollbar.
    static BODY: ScrollHandle = ScrollHandle::new();
}

/// One line of the F1 sheet: its section, what the key does, the key.
type Line = (&'static str, String, String);

impl Workspace {
    // ---- The F1 sheet and About ----

    pub fn open_info(&mut self, what: Info) {
        self.ctx = None;
        self.palette = None;
        self.info = Some(what);
        // A sheet opens at its top, with its scrollbar in sight.
        BODY.with(|b| {
            b.set_offset(point(px(0.), px(0.)));
            crate::controls::overlay_scrollbar_show(b);
        });
        if what == Info::Keys {
            self.input_open(KEYS_SEARCH, "");
        }
    }

    pub fn close_info(&mut self) {
        self.info = None;
        self.inputs_clear(KEYS_SEARCH);
    }

    /// The keys this client has, in the sheet's order: the keymap's actions, then the fixed keys.
    fn shortcut_lines(&self) -> Vec<Line> {
        let name = &self.main_name;
        let mac = cfg!(target_os = "macos");
        // DESCRIBE in app/keys.ts, then FIXED_SHORTCUTS in ui/infoDialogs.ts.
        vec![
            ("File", "New session in the highlighted worktree, as its + does. A project with one worktree has its start choices in its ⋯ menu. On a remote Host, in a folder on that Host".into(), label_of("new-session")),
            ("File", "New worktree".into(), label_of("new-worktree")),
            ("File", "Add project".into(), label_of("add-project")),
            ("File", "Show the files on this Host. Insert puts a path into the focused pane".into(), label_of("images")),
            ("File", "Settings".into(), label_of("settings")),
            ("File", "Quit Skiff. Sessions keep running in skiffd".into(), label_of("quit")),
            ("Edit", "Copy the terminal selection. In Settings, the selected text in the field".into(), label_of("copy")),
            ("Edit", "Paste into the terminal. A file or an image is saved to Files and its path typed. In Settings, into the field. A one-line field gets one line".into(), label_of("paste")),
            ("Edit", "Show Settings › Files".into(), label_of("images-gallery")),
            ("Edit", "Find in the terminal".into(), label_of("find")),
            ("Edit", "Rename the session, or the group or session row in the list".into(), label_of("rename")),
            ("Edit", "Session theme, or the theme of the group or session row in the list. On a project or another row, the project theme".into(), label_of("theme")),
            ("Edit", "End the highlighted session, or the focused pane's session. On a group row, kill all its sessions. It asks first".into(), label_of("end-session")),
            ("Project", "Menu for the highlighted row: project, worktree, group, session, Changes or Files. In mission control, the board menu: Fit. In the Ledger's Schedules tab, the schedule's menu".into(), label_of("project-menu")),
            ("Project", "Show the project in the file manager. On a file or change row, that file".into(), label_of("project-folder")),
            ("Project", "Copy the project path. On a file or change row, that file's path".into(), label_of("project-copy-path")),
            ("Project", "Project color".into(), label_of("project-color")),
            ("Project", "Show or hide Changes".into(), label_of("project-changes")),
            ("Project", "Show or hide Files".into(), label_of("project-files")),
            ("View", "Command palette. In mission control, search the cards on the board".into(), label_of("palette")),
            ("View", "Add pane right".into(), label_of("split-right")),
            ("View", "Add pane below".into(), label_of("split-down")),
            ("View", "Take the session out of its group: the focused pane, or the session row in the list. It stays selected. On a group row, ungroup. Sessions keep running. In the child pane of a Skipper split, close the split. Over a file or diff, close the preview".into(), label_of("close-pane")),
            ("View", "Next waiting session. In mission control, light the next waiting card".into(), label_of("next-waiting")),
            ("View", format!("{name}, the Skiff agent: show its pane. With none running, start it in its folder. From its pane, switch the side panel between the tree and the Skippers list"), label_of("skiff-agent")),
            ("View", format!("Show or hide the Ledger beside {name}'s pane. Only while its pane is the one pane on screen, or the left pane of its split. Focus mode keeps the Ledger, maximize hides it. In mission control, fold or open the panel under the canvas"), label_of("ledger")),
            ("View", "In a Skipper view, show the next child pane at the right of the Skipper's pane. A child is a live session of the Skipper's project or fleet, or a pane of the Skiff agent's own Ledger rows. It wraps. With the split closed, open it on the first child".into(), label_of("child-next")),
            ("View", "In a Skipper view, show the previous child pane. It wraps. With the split closed, open it on the last child".into(), label_of("child-prev")),
            ("View", format!("Switch the side panel between the tree and the Skippers list. The list shows {name} and every Skipper"), label_of("sidebar-view")),
            ("View", "Back to the last session".into(), label_of("back")),
            ("View", "Next row in the list: worktree, group, session, Changes or Files. A change or file shows its preview, which takes the keys. Changes, Files and folders keep the keys: Space opens or closes them. In Settings, the next section. In mission control, the nearest card below. In the Ledger, the next row".into(), label_of("session-next")),
            ("View", "Previous row in the list. In Settings, the previous section. In mission control, the nearest card above. In the Ledger, the previous row".into(), label_of("session-prev")),
            ("View", format!("To the current project's row in the list. The panes stay. In the sidebar, nothing. In Settings, to the section tabs. In mission control, the nearest card to the left. From the Ledger, back to {name}'s pane"), label_of("list-project")),
            ("View", format!("From a project or fleet row back to the session on screen. From {name}'s pane, into the Ledger. In Settings, into the section. In mission control, the nearest card to the right"), label_of("list-back")),
            ("View", "To the project's main worktree in the list, from any row".into(), label_of("list-main")),
            ("View", "Focus the pane to the left".into(), label_of("focus-left")),
            ("View", "Focus the pane to the right".into(), label_of("focus-right")),
            ("View", "Focus the pane above".into(), label_of("focus-up")),
            ("View", "Focus the pane below".into(), label_of("focus-down")),
            ("View", format!("Focus mode: hide the list and bars. On a session or group row, not a worktree, Changes or Files. From maximize it shows the view's panes again. Ctrl+Shift+Up/Down step through them. Going to another view ends it. With one pane it is maximize, and either key leaves it. On {name}'s pane it keeps the Ledger, and maximize from it hides the Ledger. In Mission control, Crew or Recorder"), label_of("focus-mode")),
            ("View", "Maximize the focused pane, and hide the rest. On a session row only. Ctrl+Shift+Up/Down maximize the next pane of the view. Press again to go back, to focus mode if it came from there. In mission control, the lit session; pressed again, back to mission control".into(), label_of("maximize")),
            ("View", format!("Mission control: the crew as a picture. {name} at the top, a column for each Skipper, its agents under it, lines between them. Arrows or Ctrl+Shift+Arrows light the nearest card that way. Click or Enter goes to a session. Press again or Esc to close. With text in the search, the first Esc clears it"), label_of("mission-control")),
            ("View", "Settings › Usage: each agent's plan limits, % used and reset times. Press again on the page to close Settings".into(), label_of("usage")),
            ("View", "Bigger text. On a session, its pane only: a terminal with the keys, or a session row".into(), label_of("font-bigger")),
            ("View", "Smaller text. On a session, its pane only".into(), label_of("font-smaller")),
            ("View", "Reset text size. On a session, its pane goes back to the app size".into(), label_of("font-reset")),
            ("View", "Bigger app text: the app and every terminal".into(), label_of("app-font-bigger")),
            ("View", "Smaller app text".into(), label_of("app-font-smaller")),
            ("View", "Reset app text size".into(), label_of("app-font-reset")),
            ("Help", "Next region: session list, terminal".into(), label_of("region-next")),
            ("Help", "Previous region".into(), label_of("region-prev")),
            ("Help", "This sheet".into(), label_of("shortcuts")),
            ("Projects", "Project 1 through 9, counted down the list: its Skipper, else its first pane. Folded sections do not count. In Mission control and the Skippers list, Skipper 1 through 9, counted down the Skippers list".into(), (if mac { "⌘+Option+1…9" } else { "Ctrl+Shift+1…9" }).into()),
            ("Session list", "Open or fold the focused project, fleet or Projects head".into(), "Enter / Space / ← / →".into()),
            ("Session list", "Close or remove the project from the project row".into(), "Delete / Backspace".into()),
            ("Session list", "Open or close the focused worktree".into(), "Enter / Space".into()),
            ("Session list", "Open the focused session or group".into(), "Enter".into()),
            ("Session list", "Collapse or expand the focused worktree, Changes, Files or folder".into(), "← / →".into()),
            ("Session list", "Go into the preview of the focused change, file, folder, Changes or Files".into(), "Enter".into()),
            ("Session list", "Open or close the focused Changes, Files or folder".into(), "Space".into()),
            ("Session list", "Give the keys to the preview".into(), "Tab".into()),
            ("Session list", "Close the preview. A tool that took the terminal keeps Esc".into(), "Esc".into()),
            ("Session list", "Open the file of the focused change".into(), "Shift+Enter".into()),
            ("Session list", "Extend the session selection".into(), "Shift+↑ / ↓".into()),
            ("Session list", "Make a group from the selected sessions".into(), "Enter".into()),
            ("Session list", "Clear the session selection".into(), "Esc".into()),
            ("Session list", "Rename the focused session or group".into(), "F2".into()),
            ("Session list", "End a session or remove a group".into(), "Delete / Backspace".into()),
            ("Session list", "Open the row menu".into(), "Menu / Shift+F10".into()),
            ("Ledger", "Next or previous row".into(), "↑ / ↓".into()),
            ("Ledger", "Open the row's pane or result".into(), "Enter".into()),
            ("Ledger", "Next or previous tab, button or field".into(), "Tab".into()),
            ("Ledger", "Open the schedule's menu".into(), "Menu / Shift+F10".into()),
            ("Ledger", format!("Back to {name}'s pane"), "Esc".into()),
            ("Mission control", "The nearest card that way".into(), "↑ / ↓ / ← / →".into()),
            ("Mission control", "Go to the lit session".into(), "Enter".into()),
            ("Mission control", "In the Recorder, on a task: do what the icon of its Ledger row does".into(), "Shift+Enter".into()),
            ("Mission control", "Show the whole board, zoom in, zoom out".into(), "Home / = / -".into()),
            ("Mission control", "Scroll the board, or zoom at the pointer".into(), (if mac { "Drag / wheel / ⌘+wheel" } else { "Drag / wheel / Ctrl+wheel" }).into()),
            ("Mission control", "In the Recorder: move the time window back or forward by its length".into(), "Page Up / Page Down".into()),
            ("Mission control", "In the Recorder: go back to now and follow it".into(), "End".into()),
            ("Mission control", "In the Recorder: move the time window, or zoom it at the pointer".into(), (if mac { "Drag / Shift+wheel / ⌘+wheel" } else { "Drag / Shift+wheel / Ctrl+wheel" }).into()),
            ("Mission control", "Search the board".into(), "Type".into()),
            ("Mission control", "Close. In the search, or with text in it, Esc clears the search and goes back to the board".into(), "Esc".into()),
            ("Files", "Search files".into(), "Type".into()),
            ("Files", "Go from the search to the files, and back".into(), "↓ / ↑".into()),
            ("Files", "Move to the next file".into(), "Arrows / Shift+Arrows".into()),
            ("Files", "Insert the selection and close, Pin, Copy path, Delete".into(), "Enter / P / C / Delete".into()),
            ("Files", "Close Files".into(), "Esc".into()),
            ("Settings › Files", "Select one more file, or a range".into(), (if mac { "⌘+click / Shift+click" } else { "Ctrl+click / Shift+click" }).into()),
            ("Settings › Files", "Move, or extend the selection".into(), "Arrows / Shift+Arrows".into()),
            ("Settings › Files", "Add or remove the current file".into(), "Space".into()),
            ("Settings › Files", "Select all matches".into(), (if mac { "⌘+A" } else { "Ctrl+A" }).into()),
            ("Settings › Files", "Insert, Pin, Copy path, Delete the selection".into(), "I / P / C / Delete".into()),
            ("Settings", "Change the section from its tab".into(), "↑ / ↓".into()),
            ("Settings", "Go into the section from its tab".into(), "→".into()),
            ("Settings", "Move between controls in a section".into(), "↑ / ↓ / ← / →".into()),
            ("Settings", "Back to the tab from the start of a row".into(), "←".into()),
            ("Settings", "Cut or select all in a text field".into(), (if mac { "⌘+X / ⌘+A" } else { "Ctrl+X / Ctrl+A" }).into()),
            ("Settings", "Open the list of a command field".into(), (if mac { "Option+↓ / F4" } else { "Alt+↓ / F4" }).into()),
            ("Panes", "Focus mode, or Maximize in a split, and back".into(), "Pane header buttons".into()),
            ("Panes", "Maximize in a split, focus mode alone, and back".into(), "Double-click the pane header".into()),
            ("Panes", "Focus mode, Maximize, Add pane, Rename".into(), "Right-click the pane".into()),
            ("Command palette", "Move through matches".into(), "↑ / ↓".into()),
            ("Command palette", "Run the selected match".into(), "Enter".into()),
            ("Command palette", "Close the palette".into(), "Esc".into()),
            ("Find in terminal", "Find the next or previous match".into(), "Enter / Shift+Enter".into()),
            ("Find in terminal", "Close the find bar".into(), "Esc".into()),
            ("Start-session menu", "Move through choices".into(), "↑ / ↓".into()),
            ("Start-session menu", "Start or open the Skipper".into(), "1".into()),
            ("Start-session menu", "Start the numbered choice".into(), "2…9".into()),
            ("Start-session menu", "Close the menu".into(), "Esc".into()),
            ("Empty pane", "Move through session choices".into(), "↑ / ↓ / ← / →".into()),
            ("Empty pane", "Start the numbered choice".into(), "1…9".into()),
            ("Empty pane", "Move to the next empty pane".into(), "Tab / Shift+Tab".into()),
            ("Empty pane", "Remove the pane".into(), "Delete".into()),
            ("Menus", "Move through menu items".into(), "↑ / ↓".into()),
            ("Menus", "Open a submenu".into(), "→ / Enter / Space".into()),
            ("Menus", "In Add pane and group menus, start the numbered choice".into(), "1…9".into()),
            ("Menus", "Close a menu or submenu".into(), "Esc / ←".into()),
            ("Dialogs", "Close the dialog".into(), "Esc".into()),
            ("Dialogs", "Run the selected dialog action".into(), "Enter".into()),
        ]
    }

    /// A key while a sheet is open. False: the key types a character into the search.
    pub fn info_key(&mut self, key: &str) -> bool {
        match key {
            "escape" | "f1" => self.close_info(),
            "enter" | "space" if self.info == Some(Info::Updates) => self.close_info(),
            _ => return false,
        }
        true
    }

    pub fn info_view(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.tokens;
        let what = self.info?;
        // In focus mode there is no top bar to hold the update badge.
        if what == Info::Updates {
            return (self.modes_on() && !self.mission.open).then(|| {
                div()
                    .absolute()
                    .top(px(self.title_h() + self.menu_bar_height() + 4.))
                    .right(px(4.))
                    .child(self.update_panel(cx))
                    .into_any_element()
            });
        }
        let title = if what == Info::Keys {
            crate::i18n::tr("cmd.shortcuts")
        } else {
            crate::i18n::tr("cmd.about")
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
                Button::new("info-x")
                    .focusable(false)
                    .accessibility_label("Close")
                    .line_height(phi())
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
                .line_height(px(16.))
                .border_b_1()
                .border_color(rgb(t.rule))
                .text_size(px(13.))
                .text_color(rgb(t.text_2))
                .child(div().flex_1().min_w_0().child(what))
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
                .line_height(px(14.))
                .child(key)
                .into_any_element()
        };
        let scroll = BODY.with(ScrollHandle::clone);
        let mut body = div()
            .id("info-body")
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&scroll);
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
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgb(t.text_3))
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
                if query.is_empty() {
                    body = body.child(
                        div()
                            .flex_none()
                            .px(px(20.))
                            .py(px(14.))
                            .text_size(px(12.))
                            .line_height(px(19.2))
                            .text_color(rgb(t.text_dim))
                            .child("Change an action key in client.toml, or in projects.toml while there is no client.toml. For example: [keys] palette = \"ctrl+shift+k\"."),
                    );
                } else if !any {
                    body = body.child(
                        div()
                            .p(px(20.))
                            .text_size(px(13.))
                            .text_color(rgb(t.text_dim))
                            .child("No shortcuts match."),
                    );
                }
            }
            Info::Updates => unreachable!(),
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
        let top = self.title_h() + self.menu_bar_height();
        let room = (f32::from(window.viewport_size().height) - top - 64.).max(200.);
        Some(
            div()
                .id("info-overlay")
                .absolute()
                .top(px(top))
                .bottom_0()
                .left_0()
                .right_0()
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
                        .child(
                            div()
                                .relative()
                                .min_h_0()
                                .flex()
                                .flex_col()
                                .child(body)
                                .child(self.overlay_scrollbar(&scroll)),
                        ),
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
            self.project_menu(name, self.tree_selection.project_menu_at.get().unwrap_or(at));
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
