//! Settings, over the side panel and the terminal, as
//! `appearance/settings.ts` and `styles/settings.css` draw it: the page list
//! at the left, in two groups, and the shown page at the right. Each page is
//! a module here; `kit` holds the parts they share.
mod agents;
mod appearance;
mod disk;
mod files;
mod hosts;
pub mod kit;
mod look;
mod open_with;
pub(crate) mod schedules;
mod sessions;
mod skippers;
pub mod stops;
mod tasks;
mod updates;
mod usage;

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    ScrollHandle, StatefulInteractiveElement, Styled, Window,
    base::{FocusTrapElement, Tab as PageTab, Tabs},
    div, phi,
    prelude::FluentBuilder,
    px, rgb,
};

pub use agents::name_list;
pub use files::Dialog as FilesDialog;
pub(crate) use files::size_text;

use crate::Workspace;
use crate::i18n::tr;

/// Base 1.2 keeps each Tab's focus handle in keyed state and offers no
/// handle setter. Seed that state in the same element scope so page
/// shortcuts and the Kit's roving focus use the same handle. Only Tabs
/// changes the tab-stop flag.
#[derive(IntoElement)]
struct NavigationTab {
    page: Tab,
    focus: gpui::FocusHandle,
    tab: PageTab,
}

impl RenderOnce for NavigationTab {
    fn render(self, window: &mut Window, cx: &mut gpui::App) -> impl IntoElement {
        window.use_keyed_state(self.page.prefix(), cx, |_, _| self.focus.tab_stop(false));
        self.tab.render(window, cx)
    }
}

/// A page of Settings. The first eight are the shown Host's; the last three are the app's.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Agents,
    Usage,
    Skippers,
    Tasks,
    Schedules,
    Sessions,
    Disk,
    Files,
    Appearance,
    OpenWith,
    Hosts,
    Updates,
}

const HOST_TABS: [Tab; 8] = [
    Tab::Agents,
    Tab::Usage,
    Tab::Skippers,
    Tab::Tasks,
    Tab::Schedules,
    Tab::Sessions,
    Tab::Disk,
    Tab::Files,
];
const APP_TABS: [Tab; 4] = [Tab::Appearance, Tab::OpenWith, Tab::Hosts, Tab::Updates];

/// `.set-nav`: the width of the page list in a window `window` px wide. In a
/// narrow window the page list gives its width to the page first, as the
/// `@media` rules of `styles/settings.css`.
fn nav_width(window: f32) -> f32 {
    if window <= 760. {
        152.
    } else if window <= 1000. {
        200.
    } else {
        284.
    }
}

/// `.set-main`: the width of the shown page, right of the page list. Each
/// page takes its width from here.
fn page_width(window: &Window) -> f32 {
    let width = f32::from(window.viewport_size().width);
    (width - nav_width(width)).max(0.)
}

/// `--set-label` and `--set-end` of a page `width` px wide. A narrow page
/// takes smaller columns at each end, as `@container set-main` in
/// `styles/settings.css`.
fn label_end(width: f32) -> (f32, f32) {
    if width <= 600. {
        (120., 200.)
    } else if width <= 800. {
        (160., 300.)
    } else {
        (200., 380.)
    }
}

/// Where a page's tab is among the parts of the page list: the title and a
/// band are over the first group, and a band is over the second.
fn nav_item(tab: Tab) -> usize {
    match HOST_TABS.iter().position(|t| *t == tab) {
        Some(i) => 2 + i,
        None => 3 + HOST_TABS.len() + APP_TABS.iter().position(|t| *t == tab).unwrap_or(0),
    }
}

impl Tab {
    fn name(self) -> &'static str {
        match self {
            Tab::Agents => tr("settings.tab.agents"),
            Tab::Usage => tr("settings.tab.usage"),
            Tab::Skippers => tr("settings.tab.skippers"),
            Tab::Tasks => tr("settings.tab.taskTypes"),
            Tab::Schedules => tr("settings.tab.schedules"),
            Tab::Sessions => tr("settings.tab.activity"),
            Tab::Disk => tr("settings.tab.disk"),
            Tab::Files => tr("settings.tab.images"),
            Tab::Appearance => tr("settings.tab.appearance"),
            Tab::OpenWith => tr("settings.tab.open"),
            Tab::Hosts => tr("settings.tab.hosts"),
            Tab::Updates => tr("gpui.updates"),
        }
    }

    /// The first part of the keys of the page's fields and pickers: `set.agents.`.
    fn prefix(self) -> &'static str {
        match self {
            Tab::Agents => "set.agents.",
            Tab::Usage => "set.usage.",
            Tab::Skippers => "set.skippers.",
            Tab::Tasks => "set.tasks.",
            Tab::Schedules => "set.schedules.",
            Tab::Sessions => "set.sessions.",
            Tab::Disk => "set.disk.",
            Tab::Files => "set.files.",
            Tab::Appearance => "set.appearance.",
            Tab::OpenWith => "set.open.",
            Tab::Hosts => "set.hosts.",
            Tab::Updates => "set.updates.",
        }
    }

    fn of_key(key: &str) -> Option<Tab> {
        HOST_TABS
            .into_iter()
            .chain(APP_TABS)
            .find(|t| key.starts_with(t.prefix()))
    }
}

/// The open Settings screen: the shown page and what each page keeps.
pub struct Settings {
    pub tab: Tab,
    /// The error of the last edit on the Agents page, under its table.
    pub error: Option<String>,
    pub agents: agents::State,
    pub usage: usage::State,
    pub skippers: skippers::State,
    pub tasks: tasks::State,
    ledger_page: Option<Option<String>>,
    pub sessions: sessions::State,
    pub disk: disk::State,
    pub files: files::State,
    pub appearance: appearance::State,
    update_error: Option<String>,
    pub open_with: open_with::State,
    /// The tab or control with the keys, and the scroll of the page.
    pub stops: stops::Stops,
    /// The connection the Host pages were read from, as `hosts.generation`
    /// names it, and a read of another one that waits to run.
    route: std::cell::Cell<u64>,
    rereading: std::cell::Cell<bool>,
}

impl Workspace {
    pub fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.open_settings_at(Tab::Agents, cx);
    }

    pub fn open_settings_at(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if self.settings.is_none() {
            self.ctx = None;
            self.palette = None;
            self.back = (self.keys.clone(), self.current.clone());
            self.leave_modes();
            self.settings = Some(Settings {
                tab,
                error: None,
                agents: Default::default(),
                usage: Default::default(),
                skippers: Default::default(),
                tasks: Default::default(),
                ledger_page: self.park_schedule(),
                sessions: Default::default(),
                disk: Default::default(),
                files: Default::default(),
                appearance: Default::default(),
                update_error: None,
                open_with: Default::default(),
                // As the desktop app opens: the keys on the first agent's switch.
                stops: stops::Stops::new(if tab == Tab::Agents {
                    stops::At::First("agent-on:")
                } else {
                    stops::At::Tab(tab)
                }),
                route: std::cell::Cell::new(self.hosts.generation),
                rereading: std::cell::Cell::new(false),
            });
            // The nav shows each page's count: every page reads what it counts.
            for t in HOST_TABS.into_iter().chain(APP_TABS) {
                if t != tab {
                    self.open_tab(t, false, cx);
                }
            }
            self.show_tab(tab, cx);
        } else {
            // Settings is open: the page shows, and the keys go to its tab.
            self.show_tab(tab, cx);
            self.stops_to_tab();
        }
    }

    /// Leaving a field saves it first, as a click on a tab does.
    pub fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input_blur(window, cx);
        if let Some(settings) = self.settings.take() {
            self.park_schedule();
            self.inputs_clear("set.");
            if let Some(uid) = settings.ledger_page {
                self.open_schedule(uid, cx);
            }
            self.keys = self.back.0.clone();
        }
    }

    fn show_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.settings {
            if s.tab != tab {
                // A new page starts at its top.
                s.stops.main = ScrollHandle::new();
            }
            s.tab = tab;
        }
        self.open_tab(tab, true, cx);
    }

    /// The window shows another connection than the one the Host pages were
    /// read from. Until they read again, no key, field or pick of a Host
    /// page acts: what the page kept is the other Host's.
    fn host_pages_stale(&self, tab: Tab) -> bool {
        HOST_TABS.contains(&tab)
            && self
                .settings
                .as_ref()
                .is_some_and(|s| s.route.get() != self.hosts.generation)
    }

    /// The Host pages were read for this connection.
    pub(super) fn host_pages_read(&self) {
        if let Some(s) = &self.settings {
            s.route.set(self.hosts.generation);
            s.rereading.set(false);
        }
    }

    /// A page reads its data. `shown`: it is the page on screen.
    fn open_tab(&mut self, tab: Tab, shown: bool, cx: &mut Context<Self>) {
        if self.tab_away(tab) {
            return;
        }
        match tab {
            Tab::Agents => self.open_agents(shown, cx),
            Tab::Usage => self.open_usage(shown, cx),
            Tab::Skippers => self.open_skippers(shown, cx),
            Tab::Tasks => self.open_tasks(shown, cx),
            Tab::Schedules => self.open_schedules(shown, cx),
            Tab::Sessions => self.open_sessions(shown, cx),
            Tab::Disk => self.open_disk(shown, cx),
            Tab::Files => self.open_files(shown, cx),
            Tab::Appearance => self.open_appearance(shown, cx),
            Tab::OpenWith => self.open_open_with(shown, cx),
            Tab::Hosts => self.open_hosts(shown, cx),
            Tab::Updates => {
                if shown {
                    self.hosts_reload(cx);
                }
            }
        }
    }

    /// Ctrl+Shift+Up and Down in Settings: the previous or next page.
    pub fn step_tab(&mut self, up: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.is_none() {
            return;
        }
        self.input_blur(window, cx);
        self.step_page(up, cx);
    }

    /// The previous or next page. The keys go to its tab.
    fn step_page(&mut self, up: bool, cx: &mut Context<Self>) {
        let Some(now) = self.settings.as_ref().map(|s| s.tab) else {
            return;
        };
        let all: Vec<Tab> = HOST_TABS.into_iter().chain(APP_TABS).collect();
        let at = all.iter().position(|t| *t == now).unwrap_or(0);
        let n = all.len();
        self.show_tab(all[(at + if up { n - 1 } else { 1 }) % n], cx);
        self.kbd = true;
        self.stops_to_tab();
    }

    /// A key in Settings that no field took. True: a page or a stop used it.
    /// A part of a page with keys of its own has them while it has the keys.
    pub fn settings_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(s) = &self.settings else {
            return false;
        };
        if self.tab_away(s.tab) || self.host_pages_stale(s.tab) {
            return self.stops_key(key, cx);
        }
        let own = match (s.tab, s.stops.at()) {
            (Tab::Disk, stops::At::Stop(id)) if id == disk::ROWS => self.key_disk(key, cx),
            (Tab::Sessions, stops::At::Stop(id)) if id == sessions::ROWS => {
                self.key_sessions(key, cx)
            }
            _ => false,
        };
        own || self.stops_key(key, cx)
    }

    /// A field of a page gave up the keys: Enter, Tab or a press elsewhere. `by_key`: by a key.
    pub fn settings_commit(&mut self, key: &str, text: &str, by_key: bool, cx: &mut Context<Self>) {
        if self.settings.is_none() {
            if (self.ledger_shown() || self.mission.open) && Tab::of_key(key) == Some(Tab::Schedules) {
                self.commit_schedules(key, text, cx);
            }
            return;
        }
        let _ = by_key;
        if Tab::of_key(key).is_some_and(|tab| self.tab_away(tab) || self.host_pages_stale(tab)) {
            return;
        }
        match Tab::of_key(key) {
            Some(Tab::Agents) => self.commit_agents(key, text, cx),
            Some(Tab::Usage) => self.commit_usage(key, text, cx),
            Some(Tab::Skippers) => self.commit_skippers(key, text, cx),
            Some(Tab::Tasks) => self.commit_tasks(key, text, cx),
            Some(Tab::Schedules) => self.commit_schedules(key, text, cx),
            Some(Tab::Sessions) => self.commit_sessions(key, text, cx),
            Some(Tab::Disk) => self.commit_disk(key, text, cx),
            Some(Tab::Files) => self.commit_files(key, text, cx),
            Some(Tab::Appearance) => self.commit_appearance(key, text, cx),
            Some(Tab::OpenWith) => self.commit_open_with(key, text, cx),
            Some(Tab::Hosts) => self.commit_hosts(key, text, cx),
            Some(Tab::Updates) | None => {}
        }
    }

    /// Escape in a field: the page puts the field's own text back.
    pub fn settings_cancel(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.mission.open && Tab::of_key(key) == Some(Tab::Schedules) {
            self.dismiss_schedule_sheet(cx);
        } else if self.settings.is_none() && Tab::of_key(key) == Some(Tab::Schedules) {
            let text = self.input_text(key).to_owned();
            self.commit_schedules(key, &text, cx);
            self.back_series();
        } else if let Some(tab) = Tab::of_key(key) {
            self.open_tab(tab, true, cx);
        }
    }

    /// A field's text changed: a page that filters by it draws again.
    pub fn settings_typed(&mut self, key: &str, cx: &mut Context<Self>) {
        match Tab::of_key(key) {
            Some(Tab::Schedules) => {
                let text = self.input_text(key).to_owned();
                self.commit_schedules(key, &text, cx);
            }
            Some(Tab::Appearance) => self.typed_appearance(key, cx),
            Some(Tab::Files) => self.typed_files(key, cx),
            Some(Tab::Hosts) => self.typed_hosts(key, cx),
            _ => {}
        }
    }

    /// A pick in a page's picker.
    pub fn settings_pick(&mut self, key: &str, value: &str, cx: &mut Context<Self>) {
        // The Files dialog has the gallery's picks with Settings closed.
        if self.settings.is_none() && self.images.is_none() {
            if (self.ledger_shown() || self.mission.open) && Tab::of_key(key) == Some(Tab::Schedules) {
                self.pick_schedules(key, value, cx);
            }
            return;
        }
        if Tab::of_key(key).is_some_and(|tab| self.tab_away(tab) || self.host_pages_stale(tab)) {
            return;
        }
        match Tab::of_key(key) {
            Some(Tab::Agents) => self.pick_agents(key, value, cx),
            Some(Tab::Usage) => self.pick_usage(key, value, cx),
            Some(Tab::Skippers) => self.pick_skippers(key, value, cx),
            Some(Tab::Tasks) => self.pick_tasks(key, value, cx),
            Some(Tab::Schedules) => self.pick_schedules(key, value, cx),
            Some(Tab::Sessions) => self.pick_sessions(key, value, cx),
            Some(Tab::Disk) => self.pick_disk(key, value, cx),
            Some(Tab::Files) => self.pick_files(key, value, cx),
            Some(Tab::Appearance) => self.pick_appearance(key, value, cx),
            Some(Tab::OpenWith) => self.pick_open_with(key, value, cx),
            Some(Tab::Hosts) => self.pick_hosts(key, value, cx),
            Some(Tab::Updates) | None => {}
        }
    }

    /// The count at the right of a page's tab. Empty: none.
    fn tab_count(&self, tab: Tab) -> String {
        match tab {
            Tab::Agents => self.count_agents(),
            Tab::Usage => self.count_usage(),
            Tab::Skippers => self.count_skippers(),
            Tab::Tasks => self.count_tasks(),
            Tab::Schedules => self.count_schedules(),
            Tab::Sessions => self.count_sessions(),
            Tab::Disk => self.count_disk(),
            Tab::Files => self.count_files(),
            Tab::Appearance => self.count_appearance(),
            Tab::OpenWith => self.count_open_with(),
            Tab::Hosts => self.count_hosts(),
            Tab::Updates => String::new(),
        }
    }

    pub fn settings_view(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.tokens;
        let settings = self.settings.as_ref()?;
        let now = settings.tab;
        let band = |words: String| {
            div()
                .h(px(40.))
                .flex_none()
                .flex()
                .items_center()
                .px(px(16.))
                .bg(rgb(t.head))
                .border_b_1()
                .border_color(rgb(t.rule))
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(t.text_3))
                .child(div().truncate().child(words))
        };
        let tab = |tab: Tab| {
            let on = tab == now;
            let ring = self.stop_ringed(&stops::At::Tab(tab));
            // `.set-tab`: a tab of the page list. The current page has the
            // selection mark, as in the tree.
            let control = PageTab::new(tab.prefix())
                .accessibility_label(tab.name())
                .selected(on)
                .h(px(40.))
                .flex_none()
                .relative()
                .justify_start()
                .line_height(phi())
                .gap(px(8.))
                .px(px(16.))
                .border_b_1()
                .border_color(rgb(t.rule))
                .text_size(px(13.))
                .cursor_pointer()
                .styles(|s| s.selected(|s| s.bg(t.row_sel())))
                .when(on, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(px(2.))
                            .bg(rgb(t.sel_bar)),
                    )
                })
                .when(!on, |d| d.hover(|s| s.bg(t.hover())))
                .when(ring, |d| {
                    d.child(
                        div()
                            .absolute()
                            .inset_0()
                            .border_1()
                            .border_color(rgb(t.text_3)),
                    )
                })
                .child(div().flex_1().min_w_0().truncate().child(tab.name()))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(rgb(t.text_3))
                        .child(self.tab_count(tab)),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.input_blur(window, cx);
                    this.show_tab(tab, cx);
                    this.stops_to_tab();
                    cx.notify();
                }));
            NavigationTab {
                page: tab,
                focus: settings.stops.tab_handle(tab, cx),
                tab: control,
            }
        };
        let bar = |handle: &ScrollHandle| self.overlay_scrollbar(handle);
        let nav = Tabs::new("set-nav")
            .axis(gpui::Axis::Vertical)
            .aria_label(tr("cmd.settings"))
            .size_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&settings.stops.nav)
            .child(
                div()
                    .h(px(40.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(px(16.))
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .text_size(px(13.))
                    .font_weight(FontWeight::BOLD)
                    .child(tr("cmd.settings")),
            )
            .child(band(self.shown_host_name()))
            .children(HOST_TABS.map(tab))
            .child(band(tr("settings.group.app").to_owned()))
            .children(APP_TABS.map(tab));
        let nav = div()
            .w(px(nav_width(f32::from(window.viewport_size().width))))
            .flex_none()
            .h_full()
            .relative()
            // On the glass a list is a wash over its page, not a ground of its own.
            .bg(if self.glass_level() > 0 {
                crate::tree::rgba_of(t.text, 0.03)
            } else {
                rgb(t.item).into()
            })
            .border_r_1()
            .border_color(rgb(t.rule))
            .child(nav)
            .child(bar(&settings.stops.nav));
        // Another connection shows: the Host pages read again after this
        // frame, and until then a Host page is its head.
        let stale = self.host_pages_stale(now);
        if settings.route.get() != self.hosts.generation && !settings.rereading.replace(true) {
            cx.spawn(async move |this, cx| {
                let _ = this.update(cx, |view, cx| {
                    view.settings_reread(cx);
                    cx.notify();
                });
            })
            .detach();
        }
        self.stops_begin();
        let rows = match now {
            tab if self.tab_away(tab) => self.page_away(tab, cx),
            tab if stale => vec![self.set_head(tab.name(), Vec::new(), cx)],
            Tab::Agents => self.page_agents(window, cx),
            Tab::Usage => self.page_usage(window, cx),
            Tab::Skippers => self.page_skippers(window, cx),
            Tab::Tasks => self.page_tasks(window, cx),
            Tab::Schedules => self.page_schedules(window, cx),
            Tab::Sessions => self.page_sessions(window, cx),
            Tab::Disk => self.page_disk(window, cx),
            Tab::Files => self.page_files(window, cx),
            Tab::Appearance => self.page_appearance(window, cx),
            Tab::OpenWith => self.page_open_with(window, cx),
            Tab::Hosts => self.page_hosts(window, cx),
            Tab::Updates => self.page_updates(cx),
        };
        let mut rows = rows;
        self.stops_end(window, cx);
        // `.set-head` stays at the top as the page scrolls.
        let head = (!rows.is_empty()).then(|| rows.remove(0));
        Some(
            div()
                .id("settings")
                .role(gpui::Role::Dialog)
                .aria_label(tr("cmd.settings"))
                .absolute()
                .inset_0()
                .occlude()
                // A press outside the field with the keys ends its edit.
                .capture_any_mouse_down(cx.listener(
                    |this, e: &gpui::MouseDownEvent, window, cx| {
                        // The ring of the control with the keys shows after keyboard use only.
                        this.kbd = false;
                        if let Some(s) = &this.settings {
                            s.stops.pressed.set(true);
                        }
                        this.input_press_away(e.position, window, cx);
                    },
                ))
                .flex()
                .bg(self.panel(t.bg))
                .child(nav)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .flex_col()
                        .children(head)
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .relative()
                                .child(
                                    div()
                                        .id("set-main")
                                        .size_full()
                                        .flex()
                                        .flex_col()
                                        .overflow_y_scroll()
                                        .track_scroll(&settings.stops.main)
                                        .children(rows),
                                )
                                .child(bar(&settings.stops.main)),
                        ),
                )
                // The Kit's Tab and Shift+Tab stay among the stops of Settings.
                .focus_trap("settings", &settings.stops.trap(cx))
                .into_any_element(),
        )
    }
}
