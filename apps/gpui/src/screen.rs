mod glyphs;
mod metrics;
mod protocol;
mod scroll;

pub(crate) use metrics::grid_in;

use alacritty_terminal::{
    Term,
    event::{Event, EventListener, WindowSize},
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point as CellPoint, Side},
    selection::{Selection, SelectionType},
    term::{
        TermMode,
        cell::{Cell, Flags},
        color::Colors,
        viewport_to_point,
    },
    vte::ansi::{Color, CursorShape, NamedColor, Processor, Rgb},
};
use gpui::{App, Bounds, Font, Pixels, Point, TextRun, Window, fill, point, px, rgb, size};
use skiff_core::session::{Role, SessionInfo};

use crate::theme::TermColors;

/// The desktop terminal: 13px JetBrains Mono, line height 1.3.
pub const FONT_SIZE: f32 = 13.;

#[derive(Clone, Copy, PartialEq)]
pub struct GridSize(pub u16, pub u16);
impl GridSize {
    /// The size with 2 columns and 1 line at least: the smallest grid the terminal can hold.
    pub fn usable(self) -> Self {
        Self(self.0.max(2), self.1.max(1))
    }
}

impl Dimensions for GridSize {
    fn columns(&self) -> usize {
        self.0.into()
    }
    fn screen_lines(&self) -> usize {
        self.1.into()
    }
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }
}

/// Keep replies with the grid that received the query. Snapshots are replay,
/// so only fresh output from the reply owner can answer a program.
#[derive(Clone, Default)]
pub struct Replies(std::rc::Rc<std::cell::RefCell<Vec<Event>>>);

impl EventListener for Replies {
    fn send_event(&self, event: Event) {
        if matches!(
            event,
            Event::ClipboardStore(..)
                | Event::PtyWrite(_)
                | Event::ColorRequest(..)
                | Event::TextAreaSizeRequest(_)
        ) {
            self.0.borrow_mut().push(event);
        }
    }
}

pub struct Screen {
    replies: Replies,
    pub info: SessionInfo,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) wait: Option<crate::notify::Wait>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) watch_alert: Option<crate::notify::Wait>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) watch_key: String,
    pub term: Term<Replies>,
    parser: Processor,
    framing: alacritty_terminal::vte::Parser,
    protocol: protocol::Protocol,
    pub bounds: Bounds<Pixels>,
    pub caret: Bounds<Pixels>,
    pub requested: Option<GridSize>,
    pub pending_sizes: std::collections::VecDeque<GridSize>,
    pub yielded: Option<GridSize>,
    pub retry_resize: bool,
    pub cursor_visible: bool,
    had_focus: bool,
    line_height: f32,
    scrollbar: metrics::Scrollbar,
    image_row: Option<(i32, u32, std::time::Instant)>,
    pub exited: bool,
    last_motion: Option<(u8, usize, usize)>,
    pane_wheel: scroll::Wheel,
    /// Rows hidden by wrapping or clipping beyond the grid's oldest page.
    extra_back: usize,
    /// First visible column and row of a fixed grid, also used for pointer hits.
    origin: (usize, usize),
    /// The text size and the cell width the pane is drawn with.
    pub px: f32,
    pub cell: Pixels,
    pub timer: Option<std::time::Instant>,
    pub(crate) drop_count: usize,
    pub(crate) upload: Option<crate::clipboard::UploadLine>,
    /// On the glass: the color this pane's text is measured on. `None`: the pane is solid.
    pub glass: Option<u32>,
    /// The text the find bar looks for, in lower case. Its matches on screen are lit.
    pub found: Vec<char>,
    /// For a fixed grid, the columns and lines the pane has room for. The grid keeps
    /// the daemon's size, and the pane draws its lines at this width.
    /// `None`: the pane draws the grid as it is.
    pub fit: Option<GridSize>,
    /// The lines of the last paint, when the pane wrapped them itself.
    flow: Option<Flow>,
}

/// The grid's lines at the pane's own width. Each row holds the grid cell
/// of each of its columns: the grid itself does not change.
struct Flow {
    rows: Vec<Vec<CellPoint>>,
    /// The grid line each row starts in.
    lines: Vec<i32>,
    /// The first and the last grid line on screen.
    top: i32,
    bottom: i32,
    /// The last grid line that holds text or the cursor.
    used: i32,
    /// How far the pane moved back within the oldest page.
    back: usize,
}

/// The grid's lines, wrapped again at `size`. A line the program wrapped
/// is one line here. The window follows the scroll position line by
/// line, and the empty lines under the text take no room.
fn flow_of(term: &Term<Replies>, size: GridSize, extra_back: usize) -> Flow {
    let g = term.grid();
    let (cols, room) = (usize::from(size.0.max(2)), usize::from(size.1.max(1)));
    let (wide, screen) = (g.columns(), g.screen_lines() as i32);
    let cursor = g.cursor.point;
    let length = |l: i32| {
        let row = &g[Line(l)];
        (0..wide)
            .rev()
            .find(|c| !blank(&row[Column(*c)]))
            .map_or(0, |c| c + 1)
    };
    let mut used = cursor.line.0.clamp(0, screen - 1);
    if let Some(l) = (used + 1..screen).rev().find(|l| length(*l) > 0) {
        used = l;
    }
    let offset = g.display_offset() as i32;
    // While reading history, fill the pane even if the prompt moved to the top.
    let last = if offset == 0 {
        used
    } else {
        used.max((room as i32).min(screen) - 1)
    };
    let (top, bottom) = (-offset, last - offset);
    let (mut rows, mut lines) = (Vec::new(), Vec::new());
    let mut row: Vec<CellPoint> = Vec::new();
    let mut first = top;
    for l in top..=bottom {
        let cells = &g[Line(l)];
        let wraps = cells[Column(wide - 1)].flags.contains(Flags::WRAPLINE);
        let mut len = if wraps { wide } else { length(l) };
        if l == cursor.line.0 {
            len = len.max(cursor.column.0 + 1).min(wide);
        }
        for c in 0..len {
            let flags = cells[Column(c)].flags;
            if flags.contains(Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            let need = if flags.contains(Flags::WIDE_CHAR) {
                2
            } else {
                1
            };
            if row.len() + need > cols && !row.is_empty() {
                rows.push(std::mem::take(&mut row));
                lines.push(first);
                first = l;
            }
            row.push(CellPoint::new(Line(l), Column(c)));
        }
        if !wraps || l == bottom {
            rows.push(std::mem::take(&mut row));
            lines.push(first);
            first = l + 1;
        }
    }
    let mut back = 0;
    if rows.len() > room {
        let last = rows.len() - room;
        let tail = if offset == 0 {
            // A prompt can move up into earlier lines to edit them.
            rows[..last]
                .iter()
                .position(|row| row.contains(&cursor))
                .unwrap_or(last)
        } else {
            last
        };
        if g.display_offset() == g.history_size() {
            back = extra_back.min(tail);
        }
        let cut = tail - back;
        rows.truncate(cut + room);
        lines.truncate(cut + room);
        rows.drain(..cut);
        lines.drain(..cut);
    }
    let top = lines.first().copied().unwrap_or(top);
    let bottom = rows
        .last()
        .and_then(|r| r.last())
        .map(|p| p.line.0)
        .or(lines.last().copied())
        .unwrap_or(bottom);
    Flow {
        rows,
        lines,
        top,
        bottom,
        used,
        back,
    }
}

/// A cell that shows nothing: a space on the terminal's own ground.
fn blank(cell: &Cell) -> bool {
    (cell.c == ' ' || cell.c == '\t')
        && cell.bg == Color::Named(NamedColor::Background)
        && !cell.flags.intersects(
            Flags::INVERSE | Flags::ALL_UNDERLINES | Flags::STRIKEOUT | Flags::WIDE_CHAR_SPACER,
        )
        && cell.zerowidth().is_none()
}

/// Scroll only when the cursor leaves the pane. On resize, expose as much
/// of the grid as possible without leaving a blank strip at the far edge.
fn follow(first: usize, cursor: usize, room: usize, total: usize) -> usize {
    first
        .min(cursor)
        .max((cursor + 1).saturating_sub(room))
        .min(total.saturating_sub(room))
}

/// A narrower normal screen wraps into unused rows below the prompt first.
/// Alacritty anchors those rows to the bottom, putting the new wraps into
/// history. Pull them back in the grid itself so hits and PTY output agree.
fn resize(term: &mut Term<Replies>, size: GridSize) {
    if size.columns() >= term.columns() || term.mode().contains(TermMode::ALT_SCREEN) {
        term.resize(size);
        return;
    }
    let rows = size.screen_lines();
    if rows != term.screen_lines() {
        term.resize(GridSize(term.columns() as u16, size.1));
    }
    let grid = term.grid();
    let spare = (grid.cursor.point.line.0 + 1..rows as i32)
        .rev()
        .take_while(|&l| grid[Line(l)].is_clear())
        .count();
    // History can itself wrap. Count only the new rows of the live page.
    let pull = if spare == 0 || grid.display_offset() != 0 {
        0
    } else if grid.history_size() == 0 {
        spare
    } else {
        flow_of(term, size, 0)
            .rows
            .len()
            .saturating_sub(rows - spare)
    };
    term.resize(size);
    let grid = term.grid_mut();
    let pull = pull.min(grid.history_size());
    if pull > 0 {
        grid.resize(false, rows - pull, size.columns());
        grid.resize(false, rows, size.columns());
    }
}

fn terminal_config(peek: bool) -> alacritty_terminal::term::Config {
    let mut config = alacritty_terminal::term::Config::default();
    config.scrolling_history = if peek { 10_000 } else { 2_000 };
    config.default_cursor_style.blinking = true;
    config.osc52 = alacritty_terminal::term::Osc52::OnlyCopy;
    config
}

impl Screen {
    /// When this client saw the session start to wait. `None` when it did
    /// not see it begin, and on a system with no notifications.
    pub(crate) fn wait_began(&self) -> Option<std::time::Instant> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        return self.wait.as_ref().map(crate::notify::Wait::started);
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        None
    }

    pub fn new(info: SessionInfo) -> Self {
        let size = GridSize(info.cols, info.rows).usable();
        let replies = Replies::default();
        Self {
            term: Term::new(terminal_config(info.peek), &size, replies.clone()),
            exited: info.state == skiff_core::session::SessionState::Done,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            wait: None,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            watch_alert: None,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            watch_key: String::new(),
            info,
            replies,
            parser: Processor::new(),
            framing: Default::default(),
            protocol: Default::default(),
            bounds: Default::default(),
            caret: Default::default(),
            requested: None,
            pending_sizes: Default::default(),
            yielded: None,
            retry_resize: false,
            cursor_visible: true,
            had_focus: false,
            line_height: 22.,
            scrollbar: Default::default(),
            image_row: None,
            last_motion: None,
            pane_wheel: Default::default(),
            extra_back: 0,
            origin: (0, 0),
            px: FONT_SIZE,
            cell: px(8.),
            timer: None,
            drop_count: 0,
            upload: None,
            glass: None,
            found: Vec::new(),
            fit: None,
            flow: None,
        }
    }

    /// A full-screen program has the grid: each cell keeps its place.
    pub fn fixed(&self) -> bool {
        self.term.mode().contains(TermMode::ALT_SCREEN)
    }

    /// Every line the terminal holds, scrollback too.
    fn text(&self) -> String {
        use alacritty_terminal::{
            grid::Dimensions,
            index::{Column, Point as GridPoint},
        };
        let g = self.term.grid();
        self.term.bounds_to_string(
            GridPoint::new(g.topmost_line(), Column(0)),
            GridPoint::new(g.bottommost_line(), g.last_column()),
        )
    }

    /// The terminal holds text: the command printed something.
    pub fn printed(&self) -> bool {
        !self.text().trim().is_empty()
    }

    /// The program `sh` could not find, from its message: dash, bash and busybox word it apart.
    pub fn not_found(&self) -> Option<String> {
        self.text().lines().find_map(|l| {
            let at = l
                .find(": not found")
                .or_else(|| l.find(": command not found"))?;
            l[..at]
                .rsplit(|c: char| c.is_whitespace() || c == ':')
                .next()
                .filter(|w| !w.is_empty())
                .map(str::to_owned)
        })
    }

    /// Follow the daemon while another window owns the PTY.
    pub fn follow_size(&mut self) {
        self.pending_sizes.clear();
        self.requested = None;
        let size = GridSize(self.info.cols, self.info.rows).usable();
        if !self.exited && self.term_size() != (size.0, size.1) {
            self.resize_grid(size);
        }
    }

    pub fn term_size(&self) -> (u16, u16) {
        (self.term.columns() as u16, self.term.screen_lines() as u16)
    }

    pub fn sync_deadline(&self) -> Option<std::time::Instant> {
        self.parser.sync_timeout().sync_timeout()
    }
    pub fn flush(&mut self) {
        self.parser.stop_sync(&mut self.term);
    }

    /// `taskTitle` of the desktop app: the name, else the label for an
    /// agent and the title for anything else.
    pub fn name(&self) -> String {
        let i = &self.info;
        let pick = |v: &Option<String>| v.as_deref().filter(|s| !s.is_empty()).map(str::to_owned);
        let label = (!i.label.is_empty()).then(|| i.label.clone());
        pick(&i.name)
            .or_else(|| {
                if i.role == Role::Agent {
                    label.clone().or(pick(&i.title))
                } else {
                    pick(&i.title).or(label.clone())
                }
            })
            .unwrap_or_else(|| crate::icons::agent_kind(i).to_owned())
    }

    pub(crate) fn resize_grid(&mut self, size: GridSize) {
        if self.term_size() != (size.0, size.1) {
            self.protocol.resize(size.1);
        }
        resize(&mut self.term, size);
    }

    pub fn feed(&mut self, mut data: &[u8], snapshot: Option<GridSize>) {
        self.cursor_visible = true;
        if let Some(size) = snapshot {
            self.pane_wheel = Default::default();
            self.extra_back = 0;
            self.last_motion = None;
            self.image_row = None;
            self.framing = Default::default();
            self.protocol = Default::default();
            self.protocol.resize(size.usable().1);
            self.framing.advance(&mut self.protocol, data);
            self.protocol.status = None;
            feed(
                &mut self.term,
                &mut self.parser,
                &self.replies,
                self.info.peek,
                self.requested,
                data,
                snapshot,
            );
            self.protocol.resize(self.term_size().1);
            return;
        }
        self.protocol.rows = self.term_size().1;
        while !data.is_empty() {
            // Feed through each DECRQSS before reading its cursor and margins.
            let n = self
                .framing
                .advance_until_terminated(&mut self.protocol, data);
            self.parser.advance(&mut self.term, &data[..n]);
            data = &data[n..];
            if let Some(query) = self.protocol.status.take() {
                let style = self.term.cursor_style();
                let code = match style.shape {
                    CursorShape::Beam => 6,
                    CursorShape::Underline => 4,
                    _ => 2,
                } - u8::from(style.blinking);
                self.replies
                    .send_event(Event::PtyWrite(self.protocol.response(&query, code)));
            }
        }
    }

    /// Snapshot replay clears all requests. Never answer a clipboard read.
    pub fn clipboard_write(&self) -> Option<String> {
        self.replies
            .0
            .borrow()
            .iter()
            .rev()
            .find_map(|event| match event {
                Event::ClipboardStore(_, text) if !text.is_empty() && text.len() <= (6 << 20) => {
                    Some(text.clone())
                }
                _ => None,
            })
    }

    pub fn has_replies(&self) -> bool {
        !self.replies.0.borrow().is_empty()
    }

    pub fn take_replies(&self, theme: &TermColors, answer: bool) -> Vec<u8> {
        let mut requests = self.replies.0.borrow_mut();
        if !answer || self.exited {
            requests.clear();
            return Vec::new();
        }
        let (cols, rows) = self.term_size();
        let mut data = String::new();
        for request in requests.drain(..) {
            let text = match request {
                Event::PtyWrite(text) => text,
                Event::ColorRequest(index, format) => {
                    let c = match index {
                        0..=255 => Color::Indexed(index as u8),
                        256 => Color::Named(NamedColor::Foreground),
                        257 => Color::Named(NamedColor::Background),
                        258 => Color::Named(NamedColor::Cursor),
                        _ => continue,
                    };
                    let [_, r, g, b] = color(c, self.term.colors(), theme).to_be_bytes();
                    format(Rgb { r, g, b })
                }
                Event::TextAreaSizeRequest(format) => format(WindowSize {
                    num_cols: cols,
                    num_lines: rows,
                    cell_width: (self.cell / px(1.)).round() as u16,
                    cell_height: self.line() as u16,
                }),
                _ => continue,
            };
            data.push_str(&text);
        }
        data.into_bytes()
    }

    /// The height of one line of the pane.
    pub fn line(&self) -> f32 {
        self.line_height
    }

    pub(crate) fn paint_preedit(
        &self,
        text: String,
        face: Font,
        colors: &TermColors,
        window: &mut Window,
        cx: &mut App,
    ) {
        let run = TextRun {
            len: text.len(),
            font: face,
            color: rgb(colors.bg).into(),
            background_color: Some(rgb(colors.fg).into()),
            underline: None,
            strikethrough: None,
        };
        let line = window.text_system().shape_line(text.into(), px(self.px), &[run], None);
        let origin = self.caret.origin;
        let height = px(self.line());
        let _ = line.paint_background(
            origin,
            height,
            gpui::TextAlign::Left,
            None,
            window,
            cx,
        );
        let _ = line.paint(origin, height, gpui::TextAlign::Left, None, window, cx);
    }

    pub fn hit(&self, pos: Point<Pixels>) -> (CellPoint, Side) {
        let width = self.cell;
        let p = pos - self.bounds.origin;
        if let Some(flow) = self.flow.as_ref().filter(|f| !f.rows.is_empty()) {
            let x = (p.x / width).max(0.);
            let y = (p.y / px(self.line())).max(0.) as usize;
            let under = y >= flow.rows.len();
            let y = y.min(flow.rows.len() - 1);
            let row = &flow.rows[y];
            return match row.get(x as usize).filter(|_| !under) {
                Some(cell) if x.fract() < 0.5 => (*cell, Side::Left),
                Some(cell) => (*cell, Side::Right),
                // Right of the text, or under it: the end of the row.
                None => match row.last() {
                    Some(cell) => (*cell, Side::Right),
                    None => (CellPoint::new(Line(flow.lines[y]), Column(0)), Side::Left),
                },
            };
        }
        let x = (p.x / width + self.origin.0 as f32).clamp(0., self.term.columns() as f32 - 0.001);
        let y =
            ((p.y / px(self.line())) as usize + self.origin.1).min(self.term.screen_lines() - 1);
        let side = if x.fract() < 0.5 {
            Side::Left
        } else {
            Side::Right
        };
        (
            viewport_to_point(
                self.term.grid().display_offset(),
                CellPoint::new(y, Column(x as usize)),
            ),
            side,
        )
    }

    /// Desktop insertSignal.ts marks the buffer row for one second.
    pub fn signal_image(&mut self, color: u32) {
        let grid = self.term.grid();
        self.image_row = Some((
            grid.cursor.point.line.0 + grid.history_size() as i32,
            color,
            std::time::Instant::now(),
        ));
    }

    pub fn paint(
        &mut self,
        active: bool,
        font: &Font,
        colors: &TermColors,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.had_focus |= active;
        let (width, text_px) = (self.cell, self.px);
        // With a fixed grid the pane wraps the lines itself. A full-screen program keeps the grid.
        let flow = self
            .fit
            .filter(|_| !self.fixed())
            .map(|size| flow_of(&self.term, size, self.extra_back));
        self.extra_back = flow.as_ref().map_or(0, |f| f.back);
        if flow.is_some() {
            self.origin = (0, 0);
        }
        let found = self.found_on_screen(flow.as_ref());
        let mut found_at = 0;
        let content = self.term.renderable_content();
        let grid = self.term.grid();
        // Each cell on screen: its place in the grid, then its column and row in the pane.
        let cells: Vec<(CellPoint, usize, i32)> = match &flow {
            Some(flow) => flow
                .rows
                .iter()
                .enumerate()
                .flat_map(|(y, row)| row.iter().enumerate().map(move |(x, p)| (*p, x, y as i32)))
                .collect(),
            None => {
                let (left, top) = self.origin;
                let cursor = content.cursor.point;
                let (cols, rows) = self
                    .fit
                    .map_or((grid.columns(), grid.screen_lines()), |size| {
                        (usize::from(size.0), usize::from(size.1))
                    });
                let left = follow(left, cursor.column.0, cols, grid.columns());
                let top = follow(
                    top,
                    cursor.line.0.max(0) as usize,
                    rows,
                    grid.screen_lines(),
                );
                self.origin = (left, top);
                content
                    .display_iter
                    .filter_map(|i| {
                        let x = i.point.column.0.checked_sub(left)?;
                        let y = i.point.line.0 + content.display_offset as i32 - top as i32;
                        (x < cols && (0..rows as i32).contains(&y)).then_some((i.point, x, y))
                    })
                    .collect()
            }
        };
        let tint = self
            .image_row
            .filter(|(_, _, start)| start.elapsed() < std::time::Duration::from_secs(1))
            .map(|(row, color, _)| {
                (
                    row - grid.history_size() as i32,
                    crate::theme::mix(colors.bg, color, 0.18),
                )
            });
        let height = px(self.line());
        // `minimumContrastRatio` of themes.ts: 7 on a light terminal, 4.5 on the glass.
        let min = if crate::theme::is_light(colors.bg) {
            7.
        } else if self.glass.is_some() {
            crate::theme::GLASS_CONTRAST
        } else {
            1.
        };
        // xterm's canvas uses an alpha mask for text, including CJK.
        let rendering = cx.text_rendering_mode();
        cx.set_text_rendering_mode(gpui::TextRenderingMode::Grayscale);
        let font = glyphs::face(font);
        let scale = window.scale_factor();
        let strike = px((text_px * scale / 10.).floor().max(1.) / scale);
        let strike_top = px(((self.line() - f32::from(strike)) * scale / 2.).floor() / scale);
        // The face and size are constant for this paint. Keep the last ink for each
        // plain ASCII character. Box the large shaped lines so empty slots stay small.
        let mut ascii: [Option<(u32, Box<gpui::ShapedLine>)>; 128] = std::array::from_fn(|_| None);
        for (at, x, y) in cells {
            let item = Shown {
                point: at,
                cell: &grid[at],
            };
            let flags = item.cell.flags;
            if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            let origin = self.bounds.origin + point(width * x as f32, height * y as f32);
            let w = if flags.contains(Flags::WIDE_CHAR) {
                width * 2.
            } else {
                width
            };
            let rect = Bounds::new(origin, size(w, height));
            let mut fg = color(item.cell.fg, content.colors, colors);
            let mut bg = color(item.cell.bg, content.colors, colors);
            let dim = flags.contains(Flags::DIM);
            if dim && min <= 1. {
                fg = crate::theme::mix(fg, colors.bg, 0.35);
            }
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg)
            }
            if let Some((row, tint)) = tint
                && item.point.line.0 == row
                && bg == colors.bg
            {
                bg = tint;
            }
            // xterm paints search decorations below the terminal selection.
            while found.get(found_at).is_some_and(|m| m.1 < item.point) {
                found_at += 1;
            }
            let matched = found.get(found_at).is_some_and(|m| m.0 <= item.point);
            if content
                .selection
                .as_ref()
                .is_some_and(|s| s.contains(item.point))
            {
                // WebGL preserves an explicit cell background under the selection.
                bg = if matched
                    && (flags.contains(Flags::INVERSE)
                        || item.cell.bg != Color::Named(NamedColor::Background))
                {
                    crate::theme::mix(bg, colors.selection, 128. / 255.)
                } else {
                    colors.selection
                };
                fg = colors.selection_fg.unwrap_or(fg);
            } else if matched {
                bg = FOUND;
            }
            let at_cursor = active && item.point == content.cursor.point;
            if at_cursor {
                self.caret = rect;
            }
            let cursor = at_cursor && self.cursor_visible;
            if cursor {
                if matches!(
                    content.cursor.shape,
                    CursorShape::Block | CursorShape::HollowBlock
                ) {
                    bg = colors.cursor;
                    fg = colors.cursor_fg;
                }
            }
            // The least contrast, on the cell's own ground. The block cursor keeps its two colors.
            if min > 1. && !(bg == colors.cursor && fg == colors.cursor_fg) {
                // A cell with a ground of its own is not glass.
                let clear = self.glass.filter(|_| bg == colors.bg);
                fg = crate::theme::cell_ink(fg, clear.unwrap_or(bg), min, dim, clear.is_some());
            }
            if bg != colors.bg {
                window.paint_quad(fill(rect, rgb(bg)))
            }
            // A pane without the keys: the cursor is a hollow block, as xterm draws it.
            if !active
                && self.had_focus
                && item.point == content.cursor.point
                && content.cursor.shape != CursorShape::Hidden
            {
                let c = rgb(colors.cursor);
                let (o, sz, one) = (rect.origin, rect.size, px(1.));
                for b in [
                    Bounds::new(o, size(sz.width, one)),
                    Bounds::new(o + point(px(0.), sz.height - one), size(sz.width, one)),
                    Bounds::new(o, size(one, sz.height)),
                    Bounds::new(o + point(sz.width - one, px(0.)), size(one, sz.height)),
                ] {
                    window.paint_quad(fill(b, c));
                }
            }
            if cursor && content.cursor.shape == CursorShape::Beam {
                window.paint_quad(fill(
                    Bounds::new(origin, size(px(1.), height)),
                    rgb(colors.cursor),
                ));
            }
            if cursor && content.cursor.shape == CursorShape::Underline {
                window.paint_quad(fill(
                    Bounds::new(origin + point(px(0.), height - px(1.)), size(w, px(1.))),
                    rgb(colors.cursor),
                ));
            } else if flags.intersects(Flags::ALL_UNDERLINES) {
                let ink = item
                    .cell
                    .underline_color()
                    .map_or(fg, |c| color(c, content.colors, colors));
                paint_underline(window, rect, flags, ink);
            }
            // Strike through spaces too, across the full cell advance.
            if flags.contains(Flags::STRIKEOUT) && !flags.contains(Flags::HIDDEN) {
                window.paint_quad(fill(
                    Bounds::new(origin + point(px(0.), strike_top), size(w, strike)),
                    rgb(fg),
                ));
            }
            if item.cell.c == ' ' || flags.contains(Flags::HIDDEN) {
                continue;
            }
            if ('─'..='▟').contains(&item.cell.c) && glyphs::draw(item.cell.c, rect, fg, window)
            {
                continue;
            }
            let slot = (item.cell.c.is_ascii()
                && item.cell.zerowidth().is_none()
                && !flags.intersects(Flags::BOLD | Flags::ITALIC))
            .then(|| &mut ascii[item.cell.c as usize]);
            if let Some((ink, line)) = slot.as_deref().and_then(Option::as_ref)
                && *ink == fg
            {
                let _ = line.paint(origin, height, gpui::TextAlign::Left, None, window, cx);
                continue;
            }
            let mut text = item.cell.c.to_string();
            if let Some(extra) = item.cell.zerowidth() {
                text.extend(extra)
            }
            let mut face = font.clone();
            if flags.contains(Flags::BOLD) {
                face = face.bold()
            }
            let mut oblique = false;
            if flags.contains(Flags::ITALIC) {
                let fonts = window.text_system();
                let upright = fonts.resolve_font(&face);
                face = face.italic();
                oblique = fonts.resolve_font(&face) == upright;
            }
            let run = TextRun {
                len: text.len(),
                font: face,
                color: rgb(fg).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = window
                .text_system()
                .shape_line(text.into(), px(text_px), &[run], None);
            if oblique {
                glyphs::oblique(&line, rect, window, cx);
            } else {
                let _ = line.paint(origin, height, gpui::TextAlign::Left, None, window, cx);
            }
            if let Some(slot) = slot {
                *slot = Some((fg, Box::new(line)));
            }
        }
        cx.set_text_rendering_mode(rendering);
        self.flow = flow;
        self.scrollbar.paint(
            grid.history_size(),
            grid.display_offset(),
            self.line_height,
            colors.fg,
            window,
            cx,
        );
    }
}

/// A cell on screen, with its place in the grid.
struct Shown<'a> {
    point: CellPoint,
    cell: &'a Cell,
}

/// xterm WebGL takes the RGB channels of `terminalSearch.ts`'s matchBackground.
const FOUND: u32 = 0xffb454;

/// A match: its first and last cell.
type Match = (CellPoint, CellPoint);

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

impl Screen {
    /// The matches of `query` in the lines `from` to `to`, in order. Case
    /// does not count. A line that wraps is one line with the lines it runs into.
    fn matches(&self, query: &[char], from: i32, to: i32) -> Vec<Match> {
        let g = self.term.grid();
        let (top, bottom, cols) = (g.topmost_line().0, g.bottommost_line().0, g.columns());
        let mut out = Vec::new();
        if query.is_empty() || cols == 0 {
            return out;
        }
        let wraps = |l: i32| g[Line(l)][Column(cols - 1)].flags.contains(Flags::WRAPLINE);
        let (mut l, to) = (from.max(top), to.min(bottom));
        while l > top && wraps(l - 1) {
            l -= 1;
        }
        let mut text: Vec<(char, CellPoint)> = Vec::new();
        while l <= bottom {
            for c in 0..cols {
                let cell = &g[Line(l)][Column(c)];
                if !cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    text.push((lower(cell.c), CellPoint::new(Line(l), Column(c))));
                }
            }
            if !wraps(l) || l == bottom {
                // The empty cells after the text are not text.
                while text.last().is_some_and(|(c, _)| *c == ' ') {
                    text.pop();
                }
                let mut i = 0;
                while i + query.len() <= text.len() {
                    let hit = text[i..i + query.len()]
                        .iter()
                        .zip(query)
                        .all(|((c, _), q)| c == q);
                    if hit {
                        out.push((text[i].1, text[i + query.len() - 1].1));
                        i += query.len();
                    } else {
                        i += 1;
                    }
                }
                text.clear();
                if l >= to {
                    break;
                }
            }
            l += 1;
        }
        out
    }

    /// The matches on screen, in cell order.
    fn found_on_screen(&self, flow: Option<&Flow>) -> Vec<Match> {
        if self.found.is_empty() {
            return Vec::new();
        }
        let top = -(self.term.grid().display_offset() as i32);
        let (top, bottom) = match flow {
            Some(f) => (f.top, f.bottom),
            None => (top, top + self.term.screen_lines() as i32 - 1),
        };
        self.matches(&self.found, top, bottom)
    }

    /// Find `query` in every line the terminal holds, scrollback too, as the
    /// search of xterm does: the next match after the selection, or the one
    /// before it, and from the other end after the last one. With no
    /// selection, the first match or the last. The match is selected, and a
    /// match out of sight comes to the middle of the pane. No match: no
    /// selection. True: there is a match.
    pub fn search(&mut self, query: &str, back: bool) -> bool {
        self.found = query.chars().map(lower).collect();
        let g = self.term.grid();
        let all = self.matches(&self.found, g.topmost_line().0, g.bottommost_line().0);
        let from = self
            .term
            .selection
            .as_ref()
            .and_then(|s| s.to_range(&self.term));
        let pick = match (&from, back) {
            (Some(r), false) => all.iter().find(|m| m.0 > r.end).or(all.first()),
            (Some(r), true) => all.iter().rev().find(|m| m.1 < r.start).or(all.last()),
            (None, false) => all.first(),
            (None, true) => all.last(),
        };
        let Some(&(start, end)) = pick else {
            self.term.selection = None;
            return false;
        };
        let mut selection = Selection::new(SelectionType::Simple, start, Side::Left);
        selection.update(end, Side::Right);
        self.term.selection = Some(selection);
        // The pane wraps the lines itself: the match's line comes to its middle.
        if let (Some(flow), Some(fit)) = (&self.flow, self.fit) {
            if !(flow.top..=flow.bottom).contains(&start.line.0) {
                let g = self.term.grid();
                let want = (flow.used - start.line.0 - i32::from(fit.1) / 2).max(0);
                self.extra_back = (want as usize).saturating_sub(g.history_size());
                let now = g.display_offset() as i32;
                self.term.scroll_display(Scroll::Delta(want - now));
            }
            return true;
        }
        let rows = self.term.screen_lines() as i32;
        let offset = self.term.grid().display_offset() as i32;
        if !(0..rows).contains(&(start.line.0 + offset)) {
            self.term
                .scroll_display(Scroll::Delta(rows / 2 - start.line.0 - offset));
        }
        true
    }
}

fn paint_underline(window: &mut Window, rect: Bounds<Pixels>, flags: Flags, ink: u32) {
    let color = rgb(ink);
    let width = rect.size.width;
    let top = rect.bottom() - px(3.);
    if flags.contains(Flags::UNDERCURL) {
        window.paint_underline(
            point(rect.left(), top),
            width,
            &gpui::UnderlineStyle {
                thickness: px(1.),
                color: Some(color.into()),
                wavy: true,
            },
        );
        return;
    }

    let mut line = |x, y, w| {
        window.paint_quad(fill(Bounds::new(point(x, y), size(w, px(1.))), color));
    };
    if flags.contains(Flags::DOUBLE_UNDERLINE) {
        line(rect.left(), top, width);
        line(rect.left(), top + px(2.), width);
    } else if flags.intersects(Flags::DOTTED_UNDERLINE | Flags::DASHED_UNDERLINE) {
        // Four dots or two dashes per column, including both halves of wide glyphs.
        let wide = flags.contains(Flags::WIDE_CHAR);
        let dotted = flags.contains(Flags::DOTTED_UNDERLINE);
        let columns = if wide { 2 } else { 1 };
        let count = columns * if dotted { 4 } else { 2 };
        let step = width / count as f32;
        for i in 0..count {
            line(rect.left() + step * i as f32, top + px(1.), step / 2.);
        }
    } else {
        line(rect.left(), top + px(1.), width);
    }
}

fn color(c: Color, overrides: &Colors, theme: &TermColors) -> u32 {
    let pack = |Rgb { r, g, b }| u32::from_be_bytes([0, r, g, b]);
    let index = match c {
        Color::Spec(c) => return pack(c),
        Color::Indexed(i) => i as usize,
        Color::Named(n) => n as usize,
    };
    if let Some(c) = overrides[index] {
        return pack(c);
    }
    let ansi = &theme.ansi;
    match index {
        0..16 => ansi[index],
        16..232 => {
            let n = index - 16;
            let component = |v: usize| [0u32, 95, 135, 175, 215, 255][v % 6];
            component(n / 36) << 16 | component(n / 6) << 8 | component(n)
        }
        232..256 => (8 + 10 * (index as u32 - 232)) * 0x010101,
        256 => theme.fg,
        257 => theme.bg,
        258 => theme.cursor,
        // Dim colors.
        259..267 => crate::theme::mix(ansi[index - 259], theme.bg, 0.35),
        _ => theme.fg,
    }
}

/// Bytes from the daemon go into the grid. A snapshot starts a new grid of
/// its size, then the grid takes the size the pane asked for.
fn feed(
    term: &mut Term<Replies>,
    parser: &mut Processor,
    replies: &Replies,
    peek: bool,
    requested: Option<GridSize>,
    data: &[u8],
    snapshot: Option<GridSize>,
) {
    if let Some(size) = snapshot {
        // A session that has no size yet reports 0 by 0. A grid with no line
        // has no damage line either, and the next byte would index it.
        let size = size.usable();
        replies.0.borrow_mut().clear();
        *parser = Processor::new();
        *term = Term::new(terminal_config(peek), &size, replies.clone());
    }
    parser.advance(term, data);
    if snapshot.is_some() {
        // A synchronized replay must not defer clipboard writes or replies.
        parser.stop_sync(term);
        replies.0.borrow_mut().clear();
    }
    if snapshot.is_some()
        && let Some(size) = requested
    {
        resize(term, size.usable());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A snapshot of a session with no size, then synchronized output, as a
    /// starting agent sends it: the grid keeps one line, and nothing panics.
    #[test]
    fn a_snapshot_with_no_size_takes_output() {
        let replies = Replies::default();
        let mut term = Term::new(Default::default(), &GridSize(80, 24), replies.clone());
        let mut parser = Processor::new();
        feed(
            &mut term,
            &mut parser,
            &replies,
            false,
            None,
            b"",
            Some(GridSize(0, 0)),
        );
        assert_eq!((term.columns(), term.screen_lines()), (2, 1));
        feed(
            &mut term,
            &mut parser,
            &replies,
            false,
            None,
            b"\x1b[6n",
            Some(GridSize(2, 1)),
        );
        assert!(
            replies.0.borrow().is_empty(),
            "a replay must not send input"
        );
        feed(
            &mut term,
            &mut parser,
            &replies,
            false,
            None,
            b"\x1b[6n",
            None,
        );
        assert_eq!(replies.0.borrow_mut().drain(..).count(), 1);
        feed(
            &mut term,
            &mut parser,
            &replies,
            false,
            None,
            b"\x1b[?2026h\x1b[H\rhi\r\n\x1b[?2026l",
            None,
        );
        // The pane asked for a size: a new snapshot with no size, held in a
        // synchronized update, then more output and the end of the update.
        let asked = Some(GridSize(80, 24));
        feed(
            &mut term,
            &mut parser,
            &replies,
            false,
            asked,
            b"\x1b[?2026h\x1b[5;5H",
            Some(GridSize(0, 0)),
        );
        assert_eq!((term.columns(), term.screen_lines()), (80, 24));
        feed(
            &mut term,
            &mut parser,
            &replies,
            false,
            asked,
            b"\rok\x1b[?2026l",
            None,
        );
        parser.stop_sync(&mut term);
    }

    #[test]
    fn fixed_grid_follows_the_cursor_without_scaling() {
        // A narrow split shows 30 of the 120 columns. Stay put until
        // the cursor leaves it, then follow in either direction.
        let left = follow(0, 119, 30, 120);
        assert_eq!(left, 90);
        assert_eq!(follow(left, 95, 30, 120), left);
        assert_eq!(follow(left, 4, 30, 120), 4);
        assert_eq!(follow(left, 119, 160, 120), 0);
        assert_eq!(follow(0, 39, 1, 40), 39);
    }

    /// On a fixed grid a line longer than the pane wraps in the pane, to its last
    /// letter, and the grid keeps its size. The cursor's cell stays on screen.
    #[test]
    fn a_narrow_pane_wraps_the_lines_itself() {
        let mut term = Term::new(Default::default(), &GridSize(40, 10), Replies::default());
        let mut parser: Processor = Processor::new();
        let line = "a".repeat(49) + "Z";
        parser.advance(&mut term, format!("top\r\n{line}\r\n$ ").as_bytes());
        let flow = flow_of(&term, GridSize(20, 10), 0);
        let text: Vec<String> = flow
            .rows
            .iter()
            .map(|r| r.iter().map(|p| term.grid()[*p].c).collect())
            .collect();
        let full = "a".repeat(20);
        assert_eq!(text, ["top", &full, &full, "aaaaaaaaaZ", "$  "]);
        assert_eq!((term.columns(), term.screen_lines()), (40, 10));
        let cursor = term.grid().cursor.point;
        assert!(flow.rows.iter().flatten().any(|p| *p == cursor));
        // A pane with less room than the text: the last rows show.
        let flow = flow_of(&term, GridSize(20, 2), 0);
        assert_eq!(flow.rows.len(), 2);
        assert_eq!(flow.rows[1].last(), Some(&cursor));
        // Even before the grid has history, the pane can scroll to the first row.
        let flow = flow_of(&term, GridSize(20, 2), 3);
        assert_eq!(flow.top, 0);
        assert_eq!(flow.rows[0].len(), 3);
    }
}
