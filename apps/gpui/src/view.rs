//! The window around the tree: top bar, panes, status bar and menus, as
//! `styles/shell*.css`, `styles/terminal.css` and `styles/menus.css` draw them.
use alacritty_terminal::{
    grid::Scroll,
    selection::{Selection, SelectionType},
};
use gpui::{prelude::*, *};
use skiff_core::{
    group::{Layout, SplitDir},
    session::SessionState,
};

use crate::{
    Menu, Workspace,
    daemon::Command,
    icons,
    screen::{self, GridSize},
    tree::rgba_of,
};

/// The pane head; the terminal keeps 8px above and below, 16px at the sides.
const HEAD: f32 = 40.;

impl Workspace {
    fn top_bar(&self) -> impl IntoElement {
        let t = self.tokens;
        let waiting = self
            .screens
            .iter()
            .filter(|s| s.info.state == SessionState::Waiting)
            .count();
        let unread = self
            .screens
            .iter()
            .filter(|s| s.info.unread && s.info.state != SessionState::Waiting)
            .count();
        let cell = || div().h_full().flex().items_center().gap(px(8.)).px(px(16.));
        div()
            .h(px(48.))
            .flex_none()
            .flex()
            .items_center()
            .bg(rgb(t.frame))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                cell()
                    .w(px(284.))
                    .font_family("Skiff Wordmark")
                    .text_size(px(17.))
                    .text_color(rgb(t.text))
                    .child("SKIFF"),
            )
            .child(div().flex_1())
            .when(waiting > 0, |d| {
                d.child(
                    cell()
                        .bg(rgb(t.waiting_bg))
                        .text_color(rgb(t.waiting_text))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(
                            svg()
                                .path(icons::path("bell"))
                                .size(px(16.))
                                .text_color(rgb(t.waiting)),
                        )
                        .child("Waiting")
                        .child(num(waiting, t.waiting_text)),
                )
            })
            .when(unread > 0, |d| {
                d.child(
                    cell()
                        .text_color(rgb(t.text_2))
                        .child(
                            svg()
                                .path(icons::path("flag"))
                                .size(px(16.))
                                .text_color(rgb(t.text_3)),
                        )
                        .child("Unread")
                        .child(num(unread, t.text_3)),
                )
            })
            .child(
                cell()
                    .text_color(rgb(t.text_2))
                    .child(
                        svg()
                            .path(icons::path("monitor"))
                            .size(px(16.))
                            .text_color(rgb(t.text_3)),
                    )
                    .child(match self.mode {
                        crate::launch::Mode::Private => "This computer (private skiffd)",
                        crate::launch::Mode::Test => "Test skiffd",
                        crate::launch::Mode::Live => "This computer (live skiffd)",
                    }),
            )
    }

    fn status_bar(&self) -> impl IntoElement {
        let t = self.tokens;
        let count = |st: SessionState| self.screens.iter().filter(|s| s.info.state == st).count();
        let unread = self.screens.iter().filter(|s| s.info.unread).count();
        let mut summary = vec![format!("{} sessions", self.screens.len())];
        for (n, word) in [
            (count(SessionState::Waiting), "waiting"),
            (unread, "unread"),
            (count(SessionState::Working), "working"),
        ] {
            if n > 0 {
                summary.push(format!("{n} {word}"));
            }
        }
        let pid = self
            .connection
            .client
            .daemon_pid
            .map(|p| format!(" · pid {p}"))
            .unwrap_or_default();
        div()
            .h(px(32.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(20.))
            .px(px(16.))
            .bg(rgb(t.frame))
            .border_t_1()
            .border_color(rgb(t.rule))
            .text_size(px(12.))
            .text_color(rgb(t.text_3))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().size(px(7.)).bg(rgb(t.working)))
                    .child("skiffd"),
            )
            .child("All projects")
            .child(summary.join(" · "))
            .when_some(self.error.clone(), |d, e| {
                d.child(div().truncate().min_w_0().text_color(rgb(t.error)).child(e))
            })
            .child(div().flex_1())
            .child(
                div()
                    .font_family("JetBrains Mono")
                    .truncate()
                    .child(format!("{}{pid}", self.socket)),
            )
    }

    fn pane(&self, i: usize, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let s = &self.screens[i];
        let id = s.info.id.clone();
        let active = self.active.as_deref() == Some(id.as_str());
        let colors = self.term_colors(&s.info).clone();
        let pane_bg = colors.bg;
        let place = self.session_place(&s.info);
        let pc = self.project_color(place.map(|p| &self.projects[p.project]));
        let waiting = s.info.state == SessionState::Waiting;
        let view = cx.entity();
        let surface_id = id.clone();
        let surface = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                if active {
                    window.handle_input(
                        &view.read(cx).focus,
                        ElementInputHandler::new(bounds, view.clone()),
                        cx,
                    );
                }
                view.update(cx, |this, cx| {
                    let Some(i) = this.find(&surface_id) else {
                        return;
                    };
                    // Live mode: the desktop app owns the PTY size. The grid
                    // keeps the size of the daemon's snapshot, clipped to the pane.
                    let live = this.live();
                    let width = this.width;
                    let screen = &mut this.screens[i];
                    screen.bounds = bounds;
                    let size = GridSize(
                        ((bounds.size.width / width) as u16).max(2),
                        ((bounds.size.height / px(screen::HEIGHT)) as u16).max(1),
                    );
                    if !live && !screen.exited && screen.requested != Some(size) {
                        screen.term.resize(size);
                        screen.requested = Some(size);
                        let _ = this.connection.commands.try_send(Command::Resize(
                            screen.info.id.clone(),
                            size.0,
                            size.1,
                        ));
                    }
                    let colors = colors.clone();
                    let face = this.face.clone();
                    let screen = &mut this.screens[i];
                    screen.paint(active, &face, width, &colors, window, cx);
                    if active && !this.marked.is_empty() {
                        let text = this.marked.clone();
                        let run = TextRun {
                            len: text.len(),
                            font: face,
                            color: rgb(colors.bg).into(),
                            background_color: Some(rgb(colors.fg).into()),
                            underline: None,
                            strikethrough: None,
                        };
                        let line = window.text_system().shape_line(
                            text.into(),
                            px(screen::FONT_SIZE),
                            &[run],
                            None,
                        );
                        let origin = this.screens[i].caret.origin;
                        let height = px(screen::HEIGHT);
                        let _ = line.paint_background(origin, height, window, cx);
                        let _ = line.paint(origin, height, window, cx);
                    }
                });
            },
        )
        .size_full();

        let kind = icons::agent_kind(&s.info);
        let note = status_note(&s.info);
        let head_bg = if waiting { t.waiting_bg } else { pane_bg };
        let title_color = if active {
            t.text
        } else if waiting {
            t.waiting_text
        } else {
            t.text_3
        };
        let (down_id, wheel_id) = (id.clone(), id.clone());
        let head = div()
            .id(SharedString::from(format!("head:{id}")))
            .group("pane-head")
            .flex_none()
            .h(px(HEAD))
            .flex()
            .items_center()
            .gap(px(10.))
            .pl(px(16.))
            .bg(rgb(head_bg))
            .text_size(px(12.))
            .text_color(rgb(t.text_2))
            .child(
                svg()
                    .path(icons::path(kind))
                    .size(px(14.))
                    .flex_none()
                    .text_color(rgb(icons::agent_color(kind))),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .font_weight(if active || waiting {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(rgba_of(
                        title_color,
                        if s.info.state == SessionState::Done {
                            0.5
                        } else {
                            1.
                        },
                    ))
                    .child(s.name()),
            )
            .children(self.state_mark(&s.info))
            .when_some(note, |d, n| {
                d.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(if waiting { t.waiting_text } else { t.text_3 }))
                        .child(n),
                )
            })
            .child(div().flex_1())
            .when(active && !self.live(), |d| {
                d.child(self.head_button("split-right", SplitDir::Row, cx))
                    .child(self.head_button("split-down", SplitDir::Col, cx))
            })
            .when(
                self.live() && !s.exited && (active || self.typing.as_deref() == Some(&id)),
                |d| d.child(self.type_button(&id, cx)),
            );

        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(pane_bg))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    this.menu = None;
                    this.select(&down_id);
                    this.current = Some(format!("session:{down_id}"));
                    window.focus(&this.focus);
                    let width = this.width;
                    let Some(i) = this.find(&down_id) else { return };
                    let screen = &mut this.screens[i];
                    if screen.bounds.contains(&e.position) {
                        let (p, side) = screen.hit(e.position, width);
                        let ty = match e.click_count {
                            2 => SelectionType::Semantic,
                            3 => SelectionType::Lines,
                            _ => SelectionType::Simple,
                        };
                        screen.term.selection = Some(Selection::new(ty, p, side));
                        this.dragging = Some(down_id.clone());
                    }
                    cx.notify();
                }),
            )
            .on_scroll_wheel(cx.listener(move |this, e: &ScrollWheelEvent, _, cx| {
                let Some(i) = this.find(&wheel_id) else {
                    return;
                };
                let s = &mut this.screens[i];
                s.wheel += e.delta.pixel_delta(px(screen::HEIGHT)).y / px(screen::HEIGHT);
                let lines = s.wheel.trunc() as i32;
                s.wheel -= lines as f32;
                s.term.scroll_display(Scroll::Delta(lines));
                cx.notify();
            }))
            .child(head)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .pt(px(8.))
                    .pb(px(8.))
                    .px(px(16.))
                    .overflow_hidden()
                    .child(surface),
            )
            // The focused pane: a 2px line in the project color. A pane that waits: amber.
            .when(active || waiting, |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w_full()
                        .h(px(2.))
                        .bg(rgb(if active { pc } else { t.waiting })),
                )
            })
            .into_any_element()
    }

    fn head_button(&self, icon: &'static str, dir: SplitDir, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        div()
            .id(icon)
            .w(px(40.))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(t.hover()))
            .child(
                svg()
                    .path(icons::path(icon))
                    .size(px(14.))
                    .text_color(rgb(t.text_2)),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.split(dir);
                cx.notify();
            }))
            .into_any_element()
    }

    /// Live mode: Type gives this client's keys to the session, and Stop
    /// typing takes them back. Only one session takes them at a time.
    fn type_button(&self, id: &str, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let on = self.typing.as_deref() == Some(id);
        let id = id.to_owned();
        div()
            .id("type")
            .h_full()
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .text_size(px(12.))
            .text_color(rgb(if on { t.text } else { t.text_2 }))
            .when(on, |d| d.bg(t.hover()).font_weight(FontWeight::SEMIBOLD))
            .hover(|s| s.bg(t.hover()))
            .child(
                svg()
                    .path(icons::path("keyboard"))
                    .size(px(14.))
                    .text_color(rgb(if on { t.working } else { t.text_2 })),
            )
            .child(if on { "Stop typing" } else { "Type" })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.typing.as_deref() == Some(id.as_str()) {
                    this.typing = None;
                } else {
                    this.typing = Some(id.clone());
                    this.select(&id);
                    this.current = Some(format!("session:{id}"));
                }
                window.focus(&this.focus);
                cx.notify();
            }))
            .into_any_element()
    }

    /// Split the focused pane: a shell in its folder beside it.
    pub fn split(&mut self, dir: SplitDir) {
        let Some(i) = self.active_index() else { return };
        let cwd = self.screens[i].info.cwd.clone();
        self.start(cwd, None, Some(dir));
    }

    fn layout(&self, layout: &Layout, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        match layout {
            Layout::Pane { session } => match self.find(session) {
                Some(i) => self.pane(i, cx),
                None => div().size_full().bg(rgb(t.bg_deep)).into_any_element(),
            },
            Layout::Split { dir, ratio, a, b } => {
                let row = *dir == SplitDir::Row;
                // Panes touch; one strong rule between them.
                div()
                    .size_full()
                    .flex()
                    .when(!row, |d| d.flex_col())
                    .child(
                        div()
                            .flex_none()
                            .when(row, |d| d.w(relative(*ratio)).h_full().border_r_1())
                            .when(!row, |d| d.h(relative(*ratio)).w_full().border_b_1())
                            .border_color(rgb(t.rule_strong))
                            .child(self.layout(a, cx)),
                    )
                    .child(div().flex_1().min_w_0().min_h_0().child(self.layout(b, cx)))
                    .into_any_element()
            }
        }
    }

    fn menu_view(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.tokens;
        let (menu, at, lit) = self.menu.as_ref()?;
        let (title, project): (String, Option<&str>) = match menu {
            Menu::Launch { title, project, .. } => (title.to_uppercase(), project.as_deref()),
            Menu::AddProject => ("ADD PROJECT".into(), None),
        };
        let pc =
            self.project_color(project.and_then(|n| self.projects.iter().find(|p| p.name == n)));
        let mut rows: Vec<(String, Option<AnyElement>, String, String)> = Vec::new();
        match menu {
            Menu::Launch { .. } => {
                for (i, c) in self.launch_choices().into_iter().enumerate() {
                    let (kind, name, hint) = match c {
                        None => ("shell", "Shell".to_owned(), String::new()),
                        Some(a) => (
                            icons::agent_id_kind(&a.id, &a.command),
                            a.id.clone(),
                            a.command.clone(),
                        ),
                    };
                    let icon = svg()
                        .path(icons::path(kind))
                        .size(px(14.))
                        .text_color(rgb(icons::agent_color(kind)));
                    let key = if i < 9 {
                        (i + 1).to_string()
                    } else {
                        String::new()
                    };
                    rows.push((key, Some(icon.into_any_element()), name, hint));
                }
            }
            Menu::AddProject => {
                for p in &self.inventory {
                    let badge = div()
                        .size(px(20.))
                        .rounded(px(4.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_family("JetBrains Mono")
                        .text_size(px(10.))
                        .text_color(rgb(self.project_color(Some(p))))
                        .bg(rgba_of(self.project_color(Some(p)), 0.1))
                        .child(p.short.clone());
                    rows.push((
                        String::new(),
                        Some(badge.into_any_element()),
                        p.name.clone(),
                        short_path(&p.path),
                    ));
                }
                let folder = svg()
                    .path(icons::path("folder"))
                    .size(px(14.))
                    .text_color(rgb(t.text_2));
                rows.push((
                    String::new(),
                    Some(folder.into_any_element()),
                    "Choose folder…".into(),
                    String::new(),
                ));
            }
        }
        let mut list = div()
            .id("menu")
            .w(px(if matches!(menu, Menu::AddProject) {
                360.
            } else {
                280.
            }))
            .flex()
            .flex_col()
            .rounded(px(8.))
            .overflow_hidden()
            .bg(rgb(t.bg_panel))
            .border_1()
            .border_color(rgb(t.rule_strong))
            .shadow_lg()
            .occlude()
            .child(
                div()
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .px(px(16.))
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(t.text_3))
                    .truncate()
                    .child(title),
            );
        if matches!(menu, Menu::Launch { .. })
            && self
                .agents
                .as_ref()
                .is_some_and(|a| !a.iter().any(|a| a.enabled))
        {
            list = list.child(
                div()
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .px(px(16.))
                    .text_size(px(12.))
                    .text_color(rgb(t.text_dim))
                    .child("No agent found on PATH"),
            );
        }
        for (i, (key, icon, name, hint)) in rows.into_iter().enumerate() {
            let lit = i == *lit;
            list = list.child(
                div()
                    .id(("menu-item", i))
                    .h(px(40.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(16.))
                    .cursor_pointer()
                    .text_color(rgb(t.text))
                    .when(lit, |d| {
                        d.bg(rgba_of(pc, 0.22))
                            .border_l_2()
                            .border_color(rgb(pc))
                            .pl(px(14.))
                    })
                    .child(
                        div()
                            .w(px(10.))
                            .text_size(px(11.))
                            .text_color(rgb(t.text_dim))
                            .child(key),
                    )
                    .children(icon)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(14.))
                            .child(name),
                    )
                    .child(
                        div()
                            .max_w(px(150.))
                            .truncate()
                            .font_family("JetBrains Mono")
                            .text_size(px(11.))
                            .text_color(rgb(t.text_dim))
                            .child(hint),
                    )
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if let Some((_, _, l)) = &mut this.menu
                            && *l != i
                        {
                            *l = i;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pick(i, cx);
                        cx.notify();
                    })),
            );
        }
        Some(
            deferred(
                anchored()
                    .position(*at)
                    .snap_to_window_with_margin(px(8.))
                    .child(list),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    pub fn menu_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let n = self.menu_len();
        let Some((_, _, lit)) = &mut self.menu else {
            return false;
        };
        match key {
            "escape" => self.menu = None,
            "down" => *lit = (*lit + 1) % n.max(1),
            "up" => *lit = (*lit + n.max(1) - 1) % n.max(1),
            "enter" => {
                let i = *lit;
                self.pick(i, cx);
            }
            k if k.len() == 1 && k.as_bytes()[0].is_ascii_digit() && k != "0" => {
                let i = (k.as_bytes()[0] - b'1') as usize;
                if i < n && matches!(self.menu, Some((Menu::Launch { .. }, ..))) {
                    self.pick(i, cx);
                }
            }
            _ => {}
        }
        cx.notify();
        true
    }
}

/// `statusNote` of programStatus.ts: what the program's own report (OSC
/// 7501) adds to the state. `None` when it adds nothing.
fn status_note(s: &skiff_core::session::SessionInfo) -> Option<String> {
    let p = s.program_status.as_ref()?;
    let what = match (s.state, p.state.as_str()) {
        (SessionState::Waiting, "blocked") => match p.kind.as_deref() {
            Some("permission") => "asks for permission",
            Some("question") => "asks a question",
            Some("auth") => "asks to sign in",
            _ => "",
        },
        (SessionState::Idle, "done") if s.unread => "finished",
        (SessionState::Idle, "error") if s.unread => "failed",
        (SessionState::Working, _) if p.stalled => "no output for 5 minutes",
        _ => "",
    };
    let what = match (s.state, p.progress) {
        (SessionState::Working, Some(n)) if what.is_empty() && !p.stalled => format!("{n}% done"),
        _ => what.to_owned(),
    };
    // A message says more only while the program waits or after its turn.
    let msg = if s.state != SessionState::Working && p.state != "idle" {
        p.msg.clone().unwrap_or_default()
    } else {
        String::new()
    };
    let note = match (what.is_empty(), msg.is_empty()) {
        (false, false) => format!("{what}: {msg}"),
        (false, true) => what,
        _ => msg,
    };
    (!note.is_empty()).then_some(note)
}

/// A folder as the menu shows it: `~` for the home folder, and its tail when long.
fn short_path(p: &std::path::Path) -> String {
    let mut s = p.display().to_string();
    if let Some(home) = dirs::home_dir().map(|h| h.display().to_string())
        && let Some(rest) = s.strip_prefix(&home)
    {
        s = format!("~{rest}");
    }
    let chars: Vec<char> = s.chars().collect();
    if chars.len() > 24 {
        format!("…{}", chars[chars.len() - 23..].iter().collect::<String>())
    } else {
        s
    }
}

fn num(n: usize, color: u32) -> impl IntoElement {
    div()
        .font_family("JetBrains Mono")
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(12.))
        .text_color(rgb(color))
        .child(n.to_string())
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.tokens;
        let area = match (self.shown_group(), self.active_index()) {
            (Some(g), _) => self.layout(&g.layout.clone(), cx),
            (None, Some(i)) => self.pane(i, cx),
            (None, None) => div().size_full().bg(rgb(t.bg_deep)).into_any_element(),
        };
        let menu = self.menu_view(cx);
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(rgb(t.bg_deep))
            .text_color(rgb(t.text))
            .text_size(px(13.))
            .font_family("Inter")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if e.dragging()
                    && let Some(i) = this.dragging.as_deref().and_then(|id| this.find(id))
                {
                    let width = this.width;
                    let s = &mut this.screens[i];
                    let (p, side) = s.hit(e.position, width);
                    if let Some(selection) = &mut s.term.selection {
                        selection.update(p, side)
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.dragging = None),
            )
            .child(self.top_bar())
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_tree(cx))
                    .child(div().flex_1().min_w_0().bg(rgb(t.bg_deep)).child(area)),
            )
            .child(self.status_bar())
            .when(menu.is_some(), |d| {
                // A click outside the menu closes it.
                d.child(
                    div()
                        .id("menu-scrim")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.menu = None;
                                cx.notify();
                            }),
                        ),
                )
            })
            .children(menu)
    }
}
