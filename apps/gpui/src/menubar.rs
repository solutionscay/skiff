//! The F1 sheet and About Skiff, as `ui/infoDialogs.ts` makes them, and the
//! menu layout. The menus themselves are in `native_menu.rs`.
//!
//! A sheet is a GPUI Kit Base `Dialog`: the Kit owns the modal layer, the
//! ground and the focus trap. The search of the F1 sheet has the keys when it
//! opens, and About has them on its panel. Tab goes between the search and
//! the Esc button and stays in the sheet. Esc, F1, the Esc button and a press
//! outside close it. The row or the terminal that had the keys has them again.
use crate::i18n;
mod cli_install;
#[cfg(target_os = "macos")]
pub(crate) use cli_install::run_cli_helper;
pub(crate) use cli_install::Replacement;
mod help;
mod latency;
pub use latency::Latency;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, FontWeight, InteractiveElement, IntoElement,
    Modifiers, MouseButton, ParentElement, RenderOnce, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Window,
    base::{Button, Dialog, DialogBackdrop, DialogPopup, DialogTitle},
    div, point, px, rgb,
};

use crate::{
    Workspace,
    inputs::Look,
    keys::label_of,
    prompt::{HOST, stop, stop_has_keys},
    theme::Tokens,
    tree::rgba_of,
};

/// The field of the F1 sheet's search.
pub const KEYS_SEARCH: &str = "keys.search";
/// The stop of a sheet's Esc button.
const CLOSE: &str = "info-x";
/// `.info-panel`: the sheet's width.
const WIDTH: f32 = 560.;

/// A sheet over the window.
#[derive(Clone, Copy, PartialEq)]
pub enum Info {
    Keys,
    About,
    #[cfg(target_os = "linux")]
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

/// A sheet over the Kit's `Dialog`: the ground and the panel.
#[derive(IntoElement)]
struct Sheet {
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

impl RenderOnce for Sheet {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = self.t;
        let room = window.viewport_size();
        // `infoDialog`: with no field, the panel itself has the keys.
        if !self.field && !self.focus.contains_focused(window, cx) {
            window.focus(&self.focus, cx);
        }
        let close = |view: &Entity<Workspace>| {
            let view = view.clone();
            move |cx: &mut App| {
                view.update(cx, |this, cx| {
                    this.close_info();
                    cx.notify();
                });
            }
        };
        let escape = close(&self.view);
        let enter = close(&self.view);
        let ground = close(&self.view);
        let top = px(self.top);
        Dialog::new(cx)
            // `position: fixed; inset: 0` centers the sheet in the page.
            .pt(top)
            // The window's own bars stay clear: a press on them is theirs.
            .dismiss_below_y(top)
            .focus_handle(self.focus)
            .accessibility_label(self.title)
            // The app closes the sheet.
            .on_cancel(move |_, _, cx| {
                escape(cx);
                false
            })
            // Dialog handles Enter before the focused button can take it.
            .on_ok(move |_, window, cx| {
                if stop_has_keys(CLOSE, window) {
                    enter(cx);
                }
                false
            })
            .backdrop(
                DialogBackdrop::new().absolute().size_full().child(
                    // The scrim covers the page. What is under it takes no
                    // pointer. A press here closes.
                    div()
                        .id("info-overlay")
                        .absolute()
                        .top(top)
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .occlude()
                        .bg(t.scrim())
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
                    .max_h(px((f32::from(room.height) - self.top - 64.).max(200.)))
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
        let sheet = self.info_sheet();
        #[cfg(target_os = "linux")]
        if self.info == Some(Info::Updates) {
            self.updater.dismiss();
        }
        self.info = None;
        self.inputs_clear(KEYS_SEARCH);
        // A Settings field needs its editor back as well as its focus ring.
        if sheet && let Some(crate::settings::stops::At::Stop(id)) =
            self.settings.as_ref().map(|settings| settings.stops.at())
        {
            self.stops_go_to(&id);
        }
    }

    /// The F1 sheet or About is open: a dialog, with its own stops. The
    /// update badge is no dialog.
    pub(crate) fn info_sheet(&self) -> bool {
        matches!(self.info, Some(Info::Keys | Info::About))
    }

    /// The keys this client has, in the sheet's order: the keymap's actions, then the fixed keys.
    fn shortcut_lines(&self) -> Vec<Line> {
        let name = &self.main_name;
        let mac = cfg!(target_os = "macos");
        // The shared catalogs also name the navigation keys inside three notes.
        let navigation_note = |id: &'static str| {
            let mut words = i18n::tr(id).to_owned();
            if id == "key.focus-mode" {
                words.push_str(" / ");
                words.push_str(i18n::tr("ledger.tabSchedules"));
            }
            if mac {
                let mut actions = vec!["session-prev", "session-next"];
                if id == "key.mission-control" {
                    actions.extend(["list-project", "list-back"]);
                }
                let labels = actions.into_iter().map(label_of)
                    .filter(|key| !key.is_empty()).collect::<Vec<_>>();
                let keys = if labels.is_empty() { "—".into() } else { labels.join(" / ") };
                for token in ["Ctrl+Shift+Up/Down", "Ctrl+Shift+Arrows", "Ctrl+Shift+flechas", "Ctrl+Shift+方向键"] {
                    words = words.replace(token, &keys);
                }
            }
            i18n::fill(&words, &[("skiff-agent", name)])
        };
        // DESCRIBE in app/keys.ts, then FIXED_SHORTCUTS in ui/infoDialogs.ts.
        let mut lines: Vec<Line> = vec![
            (i18n::tr("section.file"), i18n::tr("key.new-session").into(), label_of("new-session")),
            (i18n::tr("section.file"), i18n::tr("key.new-session-in-project").into(), label_of("new-session-in-project")),
            (i18n::tr("section.file"), i18n::tr("key.new-worktree").into(), label_of("new-worktree")),
            (i18n::tr("section.file"), i18n::tr("key.add-project").into(), label_of("add-project")),
            (i18n::tr("section.file"), i18n::tr("key.images").into(), label_of("images")),
            (i18n::tr("section.file"), i18n::tr("key.settings").into(), label_of("settings")),
            (i18n::tr("section.file"), i18n::tr("key.quit").into(), label_of("quit")),
            (i18n::tr("section.edit"), i18n::tr("key.copy").into(), label_of("copy")),
            (i18n::tr("section.edit"), i18n::tr("key.paste").into(), label_of("paste")),
            (i18n::tr("section.edit"), i18n::tr("key.images-gallery").into(), label_of("images-gallery")),
            (i18n::tr("section.edit"), i18n::tr("key.find").into(), label_of("find")),
            (i18n::tr("section.edit"), i18n::tr("key.rename").into(), label_of("rename")),
            (i18n::tr("section.edit"), i18n::tr("key.theme").into(), label_of("theme")),
            (i18n::tr("section.edit"), i18n::tr("key.send-task").into(), label_of("send-task")),
            (i18n::tr("section.edit"), i18n::tr("key.end-session").into(), label_of("end-session")),
            (i18n::tr("section.project"), i18n::tr("key.project-menu").into(), label_of("project-menu")),
            (i18n::tr("section.project"), i18n::tr("key.project-folder").into(), label_of("project-folder")),
            (i18n::tr("section.project"), i18n::tr("key.project-copy-path").into(), label_of("project-copy-path")),
            (i18n::tr("section.project"), i18n::tr("key.project-color").into(), label_of("project-color")),
            (i18n::tr("section.project"), i18n::tr("gpui.keyChanges").into(), label_of("project-changes")),
            (i18n::tr("section.project"), i18n::tr("gpui.keyFiles").into(), label_of("project-files")),
            (i18n::tr("section.view"), i18n::tr("key.palette").into(), label_of("palette")),
            (i18n::tr("section.view"), i18n::tr("key.split-right").into(), label_of("split-right")),
            (i18n::tr("section.view"), i18n::tr("key.split-down").into(), label_of("split-down")),
            (i18n::tr("section.view"), i18n::tr("key.close-pane").into(), label_of("close-pane")),
            (i18n::tr("section.view"), i18n::tr("key.next-waiting").into(), label_of("next-waiting")),
            (i18n::tr("section.view"), i18n::arg("key.skiff-agent", "skiff-agent", &name), label_of("skiff-agent")),
            (i18n::tr("section.view"), i18n::tr("gpui.keyLedger").into(), label_of("ledger")),
            (i18n::tr("section.view"), i18n::tr("gpui.keyTasks").into(), label_of("ledger-tasks")),
            (i18n::tr("section.view"), i18n::tr("gpui.keySchedules").into(), label_of("ledger-schedules")),
            (i18n::tr("section.view"), i18n::tr("key.child-next").into(), label_of("child-next")),
            (i18n::tr("section.view"), i18n::tr("key.child-prev").into(), label_of("child-prev")),
            (i18n::tr("section.view"), i18n::arg("key.sidebar-view", "skiff-agent", &name), label_of("sidebar-view")),
            (i18n::tr("section.view"), i18n::tr("gpui.keyBack").into(), label_of("back")),
            (i18n::tr("section.view"), i18n::tr("gpui.keySessionNext").into(), label_of("session-next")),
            (i18n::tr("section.view"), i18n::tr("gpui.keySessionPrev").into(), label_of("session-prev")),
            (i18n::tr("section.view"), i18n::tr("gpui.keyRegionLeft").into(), label_of("list-project")),
            (i18n::tr("section.view"), i18n::tr("gpui.keyRegionRight").into(), label_of("list-back")),
            (i18n::tr("section.view"), i18n::tr("key.list-main").into(), label_of("list-main")),
            (i18n::tr("section.view"), i18n::tr("key.focus-left").into(), label_of("focus-left")),
            (i18n::tr("section.view"), i18n::tr("key.focus-right").into(), label_of("focus-right")),
            (i18n::tr("section.view"), i18n::tr("key.focus-up").into(), label_of("focus-up")),
            (i18n::tr("section.view"), i18n::tr("key.focus-down").into(), label_of("focus-down")),
            (i18n::tr("section.view"), navigation_note("key.focus-mode"), label_of("focus-mode")),
            (i18n::tr("section.view"), navigation_note("key.maximize"), label_of("maximize")),
            (i18n::tr("section.view"), navigation_note("key.mission-control"), label_of("mission-control")),
            (i18n::tr("section.view"), i18n::tr("key.usage").into(), label_of("usage")),
            (i18n::tr("section.view"), i18n::tr("key.font-bigger").into(), label_of("font-bigger")),
            (i18n::tr("section.view"), i18n::tr("key.font-smaller").into(), label_of("font-smaller")),
            (i18n::tr("section.view"), i18n::tr("key.font-reset").into(), label_of("font-reset")),
            (i18n::tr("section.view"), i18n::tr("key.app-font-bigger").into(), label_of("app-font-bigger")),
            (i18n::tr("section.view"), i18n::tr("key.app-font-smaller").into(), label_of("app-font-smaller")),
            (i18n::tr("section.view"), i18n::tr("key.app-font-reset").into(), label_of("app-font-reset")),
            (i18n::tr("section.help"), i18n::tr("gpui.keyRegionNext").into(), label_of("region-next")),
            (i18n::tr("section.help"), i18n::tr("gpui.keyRegionPrev").into(), label_of("region-prev")),
            (i18n::tr("section.help"), i18n::tr("key.shortcuts").into(), label_of("shortcuts")),
            (i18n::tr("section.projects"), i18n::tr("fixed.projects.select").into(), (if mac { "⌘+Option+1…9" } else { "Ctrl+Shift+1…9" }).into()),
            (i18n::tr("section.sessionList"), i18n::tr("fixed.list.openProject").into(), "Enter / Space / ← / →".into()),
            (i18n::tr("section.sessionList"), i18n::tr("fixed.list.closeProject").into(), "Delete / Backspace".into()),
            (i18n::tr("section.sessionList"), i18n::tr("fixed.list.openWorktree").into(), "Enter / Space".into()),
            (i18n::tr("section.sessionList"), i18n::tr("fixed.list.openSession").into(), "Enter".into()),
            (i18n::tr("section.sessionList"), i18n::tr("fixed.list.foldWorktree").into(), "← / →".into()),
            (i18n::tr("section.sessionList"), i18n::tr("fixed.list.intoPreview").into(), "Enter".into()),
            (i18n::tr("section.sessionList"), i18n::tr("fixed.list.openFolder").into(), "Space".into()),
            (i18n::tr("section.sessionList"), i18n::tr("fixed.list.closePreview").into(), "Esc".into()),
            (i18n::tr("section.sessionList"), i18n::tr("fixed.list.openChangeFile").into(), "Shift+Enter".into()),
            (i18n::tr("section.sessionList"), i18n::tr("gpui.foldGroup").into(), "Space / ← / →".into()),
            (i18n::tr("section.sessionList"), i18n::tr("gpui.togglePick").into(), "Shift+Space".into()),
            (i18n::tr("section.sessionList"), i18n::tr("gpui.batchKey").into(), label_of("end-session")),
            (i18n::tr("section.sessionList"), i18n::tr("gpui.rangeKey").into(), "Shift+↑ / ↓".into()),
            (i18n::tr("section.sessionList"), i18n::tr("fixed.list.makeGroup").into(), "Enter".into()),
            (
                i18n::tr("section.sessionList"),
                i18n::tr("gpui.skipperGroupPick").into(),
                if cfg!(target_os = "macos") { "⌘+Click / Shift+Click" } else { "Ctrl+Click / Shift+Click" }.into(),
            ),
            (i18n::tr("section.sessionList"), i18n::tr("gpui.skipperGroupMake").into(), "Enter".into()),
            (i18n::tr("section.sessionList"), i18n::tr("gpui.skipperGroupLeave").into(), label_of("close-pane")),
            (i18n::tr("section.sessionList"), i18n::tr("fixed.list.clearSelection").into(), "Esc".into()),
            (i18n::tr("section.sessionList"), i18n::tr("fixed.list.rename").into(), "F2".into()),
            (i18n::tr("section.sessionList"), i18n::tr("fixed.list.end").into(), label_of("end-session")),
            (i18n::tr("section.sessionList"), i18n::tr("fixed.list.menu").into(), "Menu / Shift+F10".into()),
            ("Ledger", i18n::tr("gpui.ledgerHead").into(), "Tab / Shift+Tab".into()),
            ("Ledger", i18n::tr("gpui.ledgerRail").into(), "↑ / ↓ / Home / End".into()),
            ("Ledger", i18n::tr("fixed.ledger.step").into(), "↑ / ↓".into()),
            ("Ledger", i18n::tr("gpui.ledgerViewStep").into(), format!("{} / {}", label_of("session-prev"), label_of("session-next"))),
            ("Ledger", i18n::tr("gpui.diffStep").into(), format!("{} / {}", label_of("session-prev"), label_of("session-next"))),
            ("Ledger", i18n::tr("fixed.ledger.open").into(), "Enter".into()),
            ("Ledger", i18n::tr("gpui.ledgerWork").into(), "↑ / ↓ / Home / End".into()),
            ("Ledger", i18n::tr("gpui.ledgerFold").into(), "Space / ← / →".into()),
            ("Ledger", i18n::tr("fixed.list.intoPreview").into(), "Enter".into()),
            ("Ledger", i18n::tr("fixed.list.openChangeFile").into(), "Shift+Enter".into()),
            ("Ledger", i18n::tr("gpui.ledgerWorktree").into(), "Enter / ↑ / ↓ / Alt+↓ / F4".into()),
            ("Ledger", i18n::tr("gpui.ledgerLeaveField").into(), "Esc".into()),
            ("Ledger", i18n::tr("gpui.ledgerBack").into(), format!("Esc / {}", label_of("list-project"))),
            (i18n::tr("section.missionControl"), i18n::tr("fixed.mission.move").into(), "↑ / ↓ / ← / →".into()),
            (i18n::tr("section.missionControl"), i18n::tr("fixed.mission.go").into(), "Enter".into()),
            (i18n::tr("section.missionControl"), i18n::tr("fixed.mission.goAlt").into(), "Shift+Enter".into()),
            (i18n::tr("section.missionControl"), i18n::tr("fixed.mission.zoom").into(), "Home / = / -".into()),
            (i18n::tr("section.missionControl"), i18n::tr("fixed.mission.pan").into(), (if mac { i18n::tr("fixed.key.dragWheelMac") } else { i18n::tr("fixed.key.dragWheel") }).into()),
            (i18n::tr("section.missionControl"), i18n::tr("fixed.mission.page").into(), "Page Up / Page Down".into()),
            (i18n::tr("section.missionControl"), i18n::tr("fixed.mission.live").into(), "End".into()),
            (i18n::tr("section.missionControl"), i18n::tr("fixed.mission.time").into(), (if mac { i18n::tr("fixed.key.dragShiftWheelMac") } else { i18n::tr("fixed.key.dragShiftWheel") }).into()),
            (i18n::tr("section.missionControl"), i18n::tr("fixed.mission.search").into(), i18n::tr("fixed.key.type").into()),
            (i18n::tr("section.missionControl"), i18n::tr("fixed.mission.close").into(), "Esc".into()),
            (i18n::tr("section.missionControl"), i18n::tr("schedules.edit").into(), "Enter".into()),
            (i18n::tr("section.missionControl"), i18n::local("Use the row action", "Ejecutar la acción de la fila", "执行行操作").into(), "Shift+Enter".into()),
            (i18n::tr("ledger.tabSchedules"), i18n::tr("gpui.schedulesWatch").into(), "Enter".into()),
            (i18n::tr("ledger.tabSchedules"), i18n::tr("gpui.schedulesRun").into(), "↑ / ↓ / Enter".into()),
            (i18n::tr("ledger.tabSchedules"), i18n::tr("gpui.schedulesBack").into(), "← / Esc".into()),
            (i18n::tr("ledger.tabSchedules"), i18n::local("Schedule menu", "Menú de programación", "计划菜单").into(), format!("{} / Menu / Shift+F10", label_of("project-menu"))),
            (i18n::tr("ledger.tabSchedules"), i18n::local("Next or previous control", "Control siguiente o anterior", "下一个或上一个控件").into(), "Tab / Shift+Tab".into()),
            (i18n::tr("section.images"), i18n::tr("fixed.images.search").into(), i18n::tr("fixed.key.type").into()),
            (i18n::tr("section.images"), i18n::tr("fixed.images.toList").into(), "↓ / ↑".into()),
            (i18n::tr("section.images"), i18n::tr("fixed.images.step").into(), i18n::tr("fixed.key.arrows").into()),
            (i18n::tr("section.images"), i18n::tr("fixed.images.actions").into(), "Enter / P / C / Delete".into()),
            (i18n::tr("section.images"), i18n::tr("fixed.images.close").into(), "Esc".into()),
            (i18n::tr("section.imagesGallery"), i18n::tr("fixed.gallery.select").into(), (if mac { "⌘+click / Shift+click" } else { "Ctrl+click / Shift+click" }).into()),
            (i18n::tr("section.imagesGallery"), i18n::tr("fixed.gallery.move").into(), i18n::tr("fixed.key.arrows").into()),
            (i18n::tr("section.imagesGallery"), i18n::tr("fixed.gallery.toggle").into(), "Space".into()),
            (i18n::tr("section.imagesGallery"), i18n::tr("fixed.gallery.selectAll").into(), (if mac { "⌘+A" } else { "Ctrl+A" }).into()),
            (i18n::tr("section.imagesGallery"), i18n::tr("fixed.gallery.actions").into(), "I / P / C / Delete".into()),
            (i18n::tr("section.settings"), i18n::tr("fixed.settings.section").into(), "↑ / ↓".into()),
            (i18n::tr("section.settings"), i18n::tr("fixed.settings.into").into(), "→".into()),
            (i18n::tr("section.settings"), i18n::tr("fixed.settings.move").into(), "↑ / ↓ / ← / →".into()),
            (i18n::tr("section.settings"), i18n::tr("fixed.settings.back").into(), "←".into()),
            (i18n::tr("section.settings"), i18n::tr("fixed.settings.cut").into(), (if mac { "⌘+X / ⌘+A" } else { "Ctrl+X / Ctrl+A" }).into()),
            (i18n::tr("section.settings"), i18n::tr("fixed.settings.list").into(), (if mac { "Option+↓ / F4" } else { "Alt+↓ / F4" }).into()),
            (i18n::tr("section.panes"), i18n::tr("fixed.panes.buttons").into(), i18n::tr("fixed.key.headerButtons").into()),
            (i18n::tr("section.panes"), i18n::tr("fixed.panes.doubleClick").into(), i18n::tr("fixed.key.doubleClick").into()),
            (i18n::tr("section.panes"), i18n::tr("fixed.panes.menu").into(), i18n::tr("fixed.key.rightClick").into()),
            (i18n::tr("section.palette"), i18n::tr("fixed.palette.move").into(), "↑ / ↓".into()),
            (i18n::tr("section.palette"), i18n::tr("fixed.palette.run").into(), "Enter".into()),
            (i18n::tr("section.palette"), i18n::tr("fixed.palette.close").into(), "Esc".into()),
            (i18n::tr("section.find"), i18n::tr("fixed.find.step").into(), "Enter / Shift+Enter".into()),
            (i18n::tr("section.find"), i18n::tr("fixed.find.close").into(), "Esc".into()),
            (i18n::tr("section.startMenu"), i18n::tr("fixed.startMenu.move").into(), "↑ / ↓".into()),
            (i18n::tr("section.startMenu"), i18n::tr("fixed.startMenu.skipper").into(), "1".into()),
            (i18n::tr("section.startMenu"), i18n::tr("fixed.startMenu.start").into(), "2…9".into()),
            (i18n::tr("section.startMenu"), i18n::tr("fixed.startMenu.close").into(), "Esc".into()),
            (i18n::tr("section.emptyPane"), i18n::tr("fixed.emptyPane.move").into(), "↑ / ↓ / ← / →".into()),
            (i18n::tr("section.emptyPane"), i18n::tr("fixed.emptyPane.start").into(), "1…9".into()),
            (i18n::tr("section.emptyPane"), i18n::tr("fixed.emptyPane.next").into(), "Tab / Shift+Tab".into()),
            (i18n::tr("section.emptyPane"), i18n::tr("fixed.emptyPane.remove").into(), "Delete".into()),
            (i18n::tr("section.menus"), i18n::tr("fixed.menus.move").into(), "↑ / ↓".into()),
            (i18n::tr("section.menus"), i18n::tr("fixed.menus.submenu").into(), "→ / Enter / Space".into()),
            (i18n::tr("section.menus"), i18n::tr("fixed.menus.start").into(), "1…9".into()),
            (i18n::tr("section.menus"), i18n::tr("fixed.menus.close").into(), "Esc / ←".into()),
            (i18n::tr("section.dialogs"), i18n::tr("fixed.dialogs.close").into(), "Esc".into()),
            (i18n::tr("section.dialogs"), i18n::tr("fixed.dialogs.run").into(), "Enter".into()),
        ];
        // The two task dialogs are off: no F1 row.
        if !crate::task_dialog::ENABLED {
            let off = [i18n::tr("key.send-task"), i18n::tr("key.new-session-in-project")];
            lines.retain(|l| !off.contains(&l.1.as_str()));
        }
        lines
    }

    /// A key while a sheet is open. False: the key types a character into the search.
    /// The Kit takes Tab, Enter, Space and Escape from the panel or the Esc
    /// button before the window has them. They are here from the search.
    pub fn info_key(
        &mut self,
        key: &str,
        m: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let sheet = self.info_sheet();
        let bare = !m.control && !m.alt && !m.platform;
        match key {
            "escape" => self.close_info(),
            "f1" if !cfg!(target_os = "macos") || bare && !m.shift => self.close_info(),
            #[cfg(target_os = "linux")]
            "tab" if bare && self.info == Some(Info::Updates) => {
                self.updater.tab(m.shift);
            }
            #[cfg(target_os = "linux")]
            "enter" | "space" if bare && self.info == Some(Info::Updates) => {
                self.update_action(self.updater.selected, cx);
            }
            // Tab stays in the sheet.
            "tab" if sheet && bare => self.dialog_tab(m.shift, window, cx),
            "enter" if sheet && stop_has_keys(CLOSE, window) => self.close_info(),
            // Enter in the search does nothing.
            "enter" if sheet => {}
            _ => return false,
        }
        true
    }

    pub fn info_view(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.tokens;
        let what = self.info?;
        // In focus mode there is no top bar to hold the update badge.
        #[cfg(target_os = "linux")]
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
        let group = SharedString::from("info-x:hover");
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
                    .child(title),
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
                            i18n::tr("keys.search"),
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
                            .child(i18n::tr("keys.note")),
                    );
                } else if !any {
                    body = body.child(
                        div()
                            .p(px(20.))
                            .text_size(px(13.))
                            .text_color(rgb(t.text_dim))
                            .child(i18n::tr("keys.none")),
                    );
                }
            }
            #[cfg(target_os = "linux")]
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
                        i18n::tr("gpui.aboutApp").into(),
                        value(env!("CARGO_PKG_VERSION").to_owned()),
                    ))
                    .child(row("skiffd".into(), value(self.connection.version.clone())))
                    .child(row(i18n::tr("about.socket").into(), value(self.socket.clone())));
                if let Some(pid) = self.connection.client.daemon_pid {
                    body = body.child(row(i18n::tr("about.pid").into(), value(pid.to_string())));
                }
                body = body.child(row(
                    i18n::tr("about.config").into(),
                    value(skiff_core::config::config_path().display().to_string()),
                ));
            }
        }
        Some(
            Sheet {
                view: cx.entity(),
                focus: stop(HOST, cx),
                t,
                title: title.to_owned(),
                content: vec![
                    head.into_any_element(),
                    div()
                        .relative()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(body)
                        .child(self.overlay_scrollbar(&scroll))
                        .into_any_element(),
                ],
                field: self.input_focus.is_some(),
                top: self.title_h() + self.menu_bar_height(),
            }
            .into_any_element(),
        )
    }

    /// The row menu of the highlighted row, as the Menu key and Ctrl+Shift+M open it.
    pub fn row_menu_key(&mut self) {
        // The lit row of the panel's Changes or Files view.
        if self.work_menu_key() {
            return;
        }
        let Some(row) = self.current.clone() else {
            return;
        };
        let at = point(px(36.), px(200.));
        if let Some(id) = self.current_skipper_group() {
            return self.skipper_group_menu(&id.to_owned(), at);
        }
        if self.skippers_view && self.skipper_menu_key(&row, at) {
            return;
        }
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
