mod daemon;
mod input;
mod screen;

use alacritty_terminal::{
    grid::Scroll,
    selection::{Selection, SelectionType},
};
use daemon::{Command, Connection, Split, Update};
use gpui::{prelude::*, *};
use screen::{BG, GridSize, Screen, TEXT};
use skiff_core::{
    group::{Group, Layout, SplitDir},
    protocol::Event,
};

struct Workspace {
    connection: Connection,
    screens: Vec<Screen>,
    active: usize,
    group: Option<usize>,
    focus: FocusHandle,
    face: Font,
    inter: bool,
    width: Pixels,
    dragging: Option<usize>,
    marked: String,
    error: Option<String>,
}

impl Workspace {
    fn new(
        mut connection: Connection,
        updates: async_channel::Receiver<Update>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus);
        let fonts = window.text_system();
        let names = fonts.all_font_names();
        let family = [
            "JetBrains Mono",
            "Menlo",
            "DejaVu Sans Mono",
            "Liberation Mono",
        ]
        .into_iter()
        .find(|f| names.iter().any(|n| n == f))
        .unwrap_or("monospace");
        let face = font(family);
        let width = fonts
            .ch_advance(fonts.resolve_font(&face), px(screen::FONT_SIZE))
            .unwrap_or(px(9.));
        cx.spawn(async move |this, cx| {
            while let Ok(update) = updates.recv().await {
                if this
                    .update(cx, |view, cx| {
                        view.apply(update, cx);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let screens = connection.sessions.drain(..).map(Screen::new).collect();
        Self {
            connection,
            screens,
            focus,
            face,
            inter: names.iter().any(|n| n == "Inter"),
            width,
            active: 0,
            group: None,
            dragging: None,
            marked: String::new(),
            error: None,
        }
    }

    fn find(&self, id: &str) -> Option<usize> {
        self.screens.iter().position(|s| s.info.id == id)
    }

    fn apply(&mut self, update: Update, cx: &mut Context<Self>) {
        match update {
            Update::Error(message) => self.error = Some(message),
            Update::Open(info, group) => {
                self.screens.push(Screen::new(*info));
                self.group = group.map(|g| {
                    if let Some(i) = self.connection.groups.iter().position(|old| old.id == g.id) {
                        self.connection.groups[i] = g;
                        return i;
                    }
                    self.connection.groups.push(g);
                    self.connection.groups.len() - 1
                });
                self.select(self.screens.len() - 1);
            }
            Update::Event(event) => {
                let id = match &event {
                    Event::Snapshot { session, .. }
                    | Event::Output { session, .. }
                    | Event::Exit { session, .. }
                    | Event::Title { session, .. }
                    | Event::SessionRemoved { session } => session,
                    _ => return,
                };
                let Some(i) = self.find(id) else { return };
                let screen = &mut self.screens[i];
                match event {
                    Event::Snapshot {
                        cols, rows, data, ..
                    } => screen.feed(&data, Some(GridSize(cols, rows))),
                    Event::Output { data, .. } => screen.feed(&data, None),
                    Event::Title { title, .. } => screen.info.title = title,
                    _ => screen.exited = true,
                }
                // A program can leave synchronized output open. Flush it at
                // the parser deadline even if no more bytes arrive.
                if let Some(deadline) = screen.sync_deadline()
                    && screen.timer != Some(deadline)
                {
                    screen.timer = Some(deadline);
                    cx.spawn(async move |this, cx| {
                        Timer::after(deadline.saturating_duration_since(std::time::Instant::now()))
                            .await;
                        let _ = this.update(cx, |view, cx| {
                            let screen = &mut view.screens[i];
                            if screen.sync_deadline() == Some(deadline) {
                                screen.flush();
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                }
            }
        }
    }

    fn select(&mut self, i: usize) {
        self.marked.clear();
        self.dragging = None;
        self.active = i;
        if let Some(index) = self.group {
            self.connection.groups[index].focus = Some(self.screens[i].info.id.clone());
        }
    }

    fn open(&mut self, dir: Option<SplitDir>) {
        let split = dir.map(|dir| Split {
            session: self.screens[self.active].info.id.clone(),
            dir,
            group: self.group.map(|i| self.connection.groups[i].id.clone()),
        });
        if self
            .connection
            .commands
            .try_send(Command::Shell(split))
            .is_err()
        {
            self.error = Some("Connection closed".into());
        }
    }

    fn group_focus(&self, g: &Group) -> Option<usize> {
        let ids = g.layout.sessions();
        g.focus
            .as_ref()
            .filter(|id| ids.contains(id))
            .and_then(|id| self.find(id))
            .or_else(|| ids.iter().find_map(|id| self.find(id)))
    }

    fn pane(&self, i: usize, cx: &Context<Self>) -> AnyElement {
        let active = self.active == i;
        let view = cx.entity();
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
                    let screen = &mut this.screens[i];
                    screen.bounds = bounds;
                    let size = GridSize(
                        ((bounds.size.width / this.width) as u16).max(2),
                        ((bounds.size.height / px(screen::HEIGHT)) as u16).max(1),
                    );
                    if !screen.exited && screen.requested != Some(size) {
                        screen.term.resize(size);
                        screen.requested = Some(size);
                        let _ = this.connection.commands.try_send(Command::Resize(
                            screen.info.id.clone(),
                            size.0,
                            size.1,
                        ));
                    }
                    screen.paint(active, &this.face, this.width, window, cx);
                    if active && !this.marked.is_empty() {
                        let text = this.marked.clone();
                        let run = TextRun {
                            len: text.len(),
                            font: this.face.clone(),
                            color: rgb(BG).into(),
                            background_color: Some(rgb(TEXT).into()),
                            underline: None,
                            strikethrough: None,
                        };
                        let line = window.text_system().shape_line(
                            text.into(),
                            px(screen::FONT_SIZE),
                            &[run],
                            None,
                        );
                        let origin = screen.caret.origin;
                        let height = px(screen::HEIGHT);
                        let _ = line.paint_background(origin, height, window, cx);
                        let _ = line.paint(origin, height, window, cx);
                    }
                });
            },
        )
        .size_full();

        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(BG))
            .border_t_2()
            .border_color(rgb(if active { 0xb69cff } else { 0x2f3742 }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    this.select(i);
                    window.focus(&this.focus);
                    let screen = &mut this.screens[i];
                    if screen.bounds.contains(&e.position) {
                        let (p, side) = screen.hit(e.position, this.width);
                        let ty = match e.click_count {
                            2 => SelectionType::Semantic,
                            3 => SelectionType::Lines,
                            _ => SelectionType::Simple,
                        };
                        screen.term.selection = Some(Selection::new(ty, p, side));
                        this.dragging = Some(i);
                    }
                    cx.notify();
                }),
            )
            .on_scroll_wheel(cx.listener(move |this, e: &ScrollWheelEvent, _, cx| {
                let s = &mut this.screens[i];
                s.wheel += e.delta.pixel_delta(px(screen::HEIGHT)).y / px(screen::HEIGHT);
                let lines = s.wheel.trunc() as i32;
                s.wheel -= lines as f32;
                s.term.scroll_display(Scroll::Delta(lines));
                cx.notify();
            }))
            .child(
                div()
                    .flex_none()
                    .h(px(36.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .text_color(rgb(0xc3c9d1))
                    .child(self.screens[i].name(i)),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .px(px(10.))
                    .overflow_hidden()
                    .child(surface),
            )
            .into_any_element()
    }

    fn layout(&self, layout: &Layout, cx: &Context<Self>) -> AnyElement {
        match layout {
            Layout::Pane { session } => self
                .find(session)
                .map(|i| self.pane(i, cx))
                .unwrap_or_else(|| div().p_3().child("Empty pane").into_any_element()),
            Layout::Split { dir, ratio, a, b } => {
                let row = *dir == SplitDir::Row;
                div()
                    .size_full()
                    .flex()
                    .when(!row, |d| d.flex_col())
                    .child(
                        div()
                            .flex_none()
                            .when(row, |d| d.w(relative(*ratio)).h_full().border_r_1())
                            .when(!row, |d| d.h(relative(*ratio)).w_full().border_b_1())
                            .border_color(rgb(0x2f3742))
                            .child(self.layout(a, cx)),
                    )
                    .child(div().flex_1().min_w_0().min_h_0().child(self.layout(b, cx)))
                    .into_any_element()
            }
        }
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut tree = div()
            .id("tree")
            .overflow_y_scroll()
            .w(px(208.))
            .flex_none()
            .h_full()
            .bg(rgb(0x13171c))
            .border_r_1()
            .border_color(rgb(0x232a33));
        let mut rows = Vec::new();
        for (i, g) in self.connection.groups.iter().enumerate() {
            if let Some(target) = self.group_focus(g) {
                rows.push((Some(i), target, g.name.clone()));
            }
        }
        let count = rows.len();
        rows.extend(
            self.screens
                .iter()
                .enumerate()
                .map(|(i, s)| (None, i, s.name(i))),
        );
        for (index, (group, target, label)) in rows.into_iter().enumerate() {
            if index == 0 || index == count {
                tree = tree.child(
                    div()
                        .mt(px(12.))
                        .h(px(28.))
                        .pl(px(14.))
                        .text_color(rgb(0x9aa3ae))
                        .child(if index == count { "Sessions" } else { "Groups" }),
                );
            }
            let selected = group == self.group && (group.is_some() || self.active == target);
            tree = tree.child(
                div()
                    .id(("row", index))
                    .flex()
                    .items_center()
                    .h(px(26.))
                    .px(px(16.))
                    .cursor_pointer()
                    .border_l_2()
                    .border_color(rgb(0x13171c))
                    .when(selected, |d| d.bg(rgb(0x2c3035)).border_color(rgb(TEXT)))
                    .when(!selected, |d| d.hover(|d| d.bg(rgb(0x1b2129))))
                    .child(div().truncate().child(label))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.group = group;
                        this.select(target);
                        cx.notify();
                    })),
            );
        }
        let mut bar = div()
            .h(px(48.))
            .flex_none()
            .flex()
            .items_center()
            .px(px(12.))
            .gap(px(8.))
            .bg(rgb(0x0b0e12))
            .border_b_1()
            .border_color(rgb(0x232a33))
            .child(
                div()
                    .w(px(188.))
                    .font_weight(FontWeight::BOLD)
                    .child("Skiff"),
            );
        for (label, dir) in [
            ("New session", None),
            ("Split right", Some(SplitDir::Row)),
            ("Split down", Some(SplitDir::Col)),
        ] {
            bar = bar.child(
                div()
                    .id(label)
                    .cursor_pointer()
                    .rounded(px(6.))
                    .px(px(10.))
                    .py(px(5.))
                    .hover(|d| d.bg(rgb(0x1b2129)))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, _| this.open(dir))),
            );
        }
        if let Some(e) = &self.error {
            bar = bar.child(div().text_color(rgb(0xff8a80)).child(e.clone()))
        }
        let area = match self.group {
            Some(g) => self.layout(&self.connection.groups[g].layout, cx),
            None => self.pane(self.active, cx),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .text_size(px(13.))
            .when(self.inter, |d| d.font_family("Inter"))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if e.dragging()
                    && let Some(i) = this.dragging
                {
                    let s = &mut this.screens[i];
                    let (p, side) = s.hit(e.position, this.width);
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
            .child(bar)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(tree)
                    .child(div().flex_1().min_w_0().child(area)),
            )
    }
}

fn main() -> anyhow::Result<()> {
    let runtime = tokio::runtime::Runtime::new()?;
    let (connection, updates) = runtime.block_on(daemon::connect())?;
    Application::new().run(move |cx| {
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1050.), px(660.)),
                    cx,
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Skiff GPUI".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| cx.new(|cx| Workspace::new(connection, updates, window, cx)),
        )
        .unwrap();
        cx.activate(true);
    });
    Ok(())
}
