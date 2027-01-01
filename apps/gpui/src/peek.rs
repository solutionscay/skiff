//! The peek: what the main area shows over the panes for a file, folder or
//! change row. It is no session to the person: no row, no group, no split.
//! skiffd owns its PTY, flagged `peek`. `terminal/peek.ts` of the desktop app.
//!
//! The current row owns the preview. A preview is a card (a folder, an app
//! that opens the file, a diff that waits), or a command in a terminal (a
//! diff, a terminal tool). A shell command starts hidden, and what it does
//! decides what shows: a tool that takes the terminal shows; a command that
//! prints and exits shows its output until a key; an app with its own window
//! never shows.
use crate::i18n;
use std::path::{Path, PathBuf};

use alacritty_terminal::{grid::Scroll, term::TermMode};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, Keystroke, ParentElement,
    ScrollEvent, Styled, base::Button, canvas, div, phi, prelude::FluentBuilder, px, rgb, svg,
};
use skiff_core::session::{Role, SessionInfo, SessionSpec, SessionState};

use crate::{
    Keys, Workspace,
    daemon::Command,
    icons,
    screen::Screen,
    theme::{TermColors, mix},
};

/// A command that has not taken the terminal by now is an app with its own window.
const APP_AFTER: std::time::Duration = std::time::Duration::from_millis(3000);
const TOOLS_URL: &str = "https://github.com/solutionscay/skiff/wiki/Open-with";

/// The peek's own terminal colors, the same under every theme:
/// `TERM_THEME` of the desktop app.
const COLORS: TermColors = TermColors {
    fg: 0xdac6f9,
    bg: 0x130d21,
    cursor: 0xe0ccff,
    cursor_fg: 0x130d21,
    selection: 0x604e79,
    selection_fg: Some(0xffffff),
    ansi: [
        0x302c36, 0xfa9390, 0x76cb89, 0xf2b036, 0x82b7fd, 0xd59ae8, 0x27ccce, 0xcabde0, 0x8f82a3,
        0xfebab6, 0x98e2a8, 0xffcf84, 0xaed0fe, 0xecb7fd, 0x69e4e5, 0xf6f4fb,
    ],
};

/// What the main area shows while a row is current.
#[derive(Clone, PartialEq)]
pub enum Preview {
    Folder(PathBuf),
    /// `base`: the default branch the diff counts from. `file`: one file,
    /// else every change. `wait`: a card first; the diff runs on Enter.
    Diff {
        wt: PathBuf,
        branch: String,
        base: Option<String>,
        file: Option<String>,
        wait: bool,
    },
    File(PathBuf),
}

#[derive(Clone, PartialEq)]
pub enum CardAct {
    /// Show in file manager.
    Folder(PathBuf),
    /// Run the row's diff.
    Diff,
    /// Open the file as Settings › Open with says.
    Open(PathBuf),
}

pub struct Card {
    /// "file", "folder" or "diff".
    pub kind: &'static str,
    pub name: String,
    pub dir: String,
    /// The Enter keycap: its words and what it runs.
    pub act: Option<(String, CardAct)>,
}

/// The command of a preview.
pub struct Tool {
    /// What was asked: the same request shows the same command again.
    pub request: String,
    pub session: Option<String>,
    pub kind: &'static str,
    pub title: String,
    pub dir: String,
    pub program: String,
    /// Skiff's diff runner: a terminal tool from the start.
    pub render: bool,
    /// On screen. Until then the command runs hidden.
    pub shown: bool,
    pub exited: bool,
    /// It took the terminal: it closes the peek when it exits.
    pub interactive: bool,
    pub got: bool,
    /// A desktop app may print diagnostics before handing off the file.
    desktop_app: bool,
    /// skiffd dropped the session: no exit code comes after this.
    pub gone: bool,
    /// A diff prints into the terminal, which follows its end. Until the
    /// person scrolls, the view stays at the diff's first line.
    pub top: bool,
}

pub struct Peek {
    /// The row that owns the preview.
    pub key: String,
    pub gen_id: u64,
    /// The user closed it. The row stays current.
    pub closed: bool,
    pub card: Option<Card>,
    pub tool: Option<Tool>,
}

/// What a plan gives the peek to run.
struct Launch {
    command: String,
    args: Vec<String>,
    cwd: PathBuf,
    program: String,
    render: bool,
    desktop_app: bool,
}

/// Connections, retries and tools must agree even if local.toml is unavailable
/// or changes while this process runs.
pub fn owner_id() -> String {
    static OWNER: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(|| crate::store::peek_owner(new_owner_id));
    OWNER.clone()
}

fn new_owner_id() -> String {
    format!(
        "gpui-{}-{:x}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    )
}

/// The file tools the last run left running: request to session and program.
pub fn stored_tools() -> std::collections::HashMap<String, (String, String)> {
    crate::store::get("peek_tools")
        .and_then(|text| serde_json::from_str::<Vec<[String; 3]>>(&text).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|[session, request, program]| (request, (session, program)))
        .collect()
}

fn shell(script: &str, cwd: &Path, kind: &str) -> Launch {
    Launch {
        command: "/bin/sh".into(),
        args: vec!["-c".into(), script.to_owned()],
        cwd: cwd.to_owned(),
        program: script.split_whitespace().next().unwrap_or(kind).to_owned(),
        render: false,
        desktop_app: false,
    }
}

fn split(path: &str) -> (String, String) {
    match path.rsplit_once('/') {
        Some((dir, name)) => (name.to_owned(), dir.to_owned()),
        None => (path.to_owned(), String::new()),
    }
}

/// The whole-worktree diff's title: what it counts from, when not HEAD.
fn all_changes(base: Option<&str>) -> String {
    match base {
        Some(base) => i18n::arg("peek.allChangesSince", "base", &base),
        None => i18n::tr("peek.allChanges").to_owned(),
    }
}

/// A plan of Settings › Open with for a file, read off the window's thread.
enum Planned {
    /// A terminal tool for the selection.
    Tool(String, PathBuf),
    /// An app, by its name: it waits for an explicit open.
    App(String),
}

impl Workspace {
    pub(crate) fn offers_find_tool(&self) -> bool {
        self.error.is_some() && self.error == self.tool_fault
    }

    pub(crate) fn find_tool(&mut self, cx: &mut Context<Self>) {
        if !self.offers_find_tool() {
            return;
        }
        let fault = self.tool_fault.take();
        self.bg(
            cx,
            || skiff_core::open::open_url(TOOLS_URL),
            move |this, result, _| {
                // A new error or a dismissal takes precedence while the browser opens.
                if this.error == fault && this.tool_fault.is_none() {
                    this.error = result.err().map(|e| e.to_string());
                    this.tool_fault = this.error.clone();
                }
            },
        );
    }

    /// A preview covers the panes.
    pub fn peek_on(&self) -> bool {
        self.peek.as_ref().is_some_and(|p| !p.closed)
    }

    fn peek_live(&self, gen_id: u64) -> bool {
        self.peek
            .as_ref()
            .is_some_and(|p| p.gen_id == gen_id && !p.closed)
    }

    pub fn tool_screen(&self, id: &str) -> Option<usize> {
        self.tools.iter().position(|s| s.info.id == id)
    }

    /// The session of the command on screen.
    pub(crate) fn shown_tool(&self) -> Option<usize> {
        let tool = self.peek.as_ref().filter(|p| !p.closed)?.tool.as_ref()?;
        tool.shown
            .then(|| self.tool_screen(tool.session.as_deref()?))
            .flatten()
    }

    // ---- The controller ----

    /// Each frame: a preview whose row is no longer current ends, and the
    /// new current row shows its own.
    pub fn sync_preview(&mut self, cx: &mut Context<Self>) {
        if self.peek_row == self.current {
            return;
        }
        self.peek_row = self.current.clone();
        let key = self.current.clone();
        self.start_preview(key, false, false, cx);
    }

    /// `startPreview`: the row's preview shows; any other ends. `fresh`
    /// (Show diff, Review all changes) runs a diff that waits.
    pub fn start_preview(
        &mut self,
        key: Option<String>,
        keys: bool,
        fresh: bool,
        cx: &mut Context<Self>,
    ) {
        if let (Some(k), Some(p)) = (&key, &self.peek)
            && p.key == *k
            && !p.closed
            && !fresh
        {
            if keys {
                self.keys = Keys::Peek;
            }
            return;
        }
        self.end_preview();
        let Some(key) = key else { return };
        let Some(preview) = self.previews.borrow().get(&key).cloned() else {
            return;
        };
        // A remote Host serves diff text. No remote path goes to a local tool.
        if !matches!(preview, Preview::Diff { .. }) && self.local_only(i18n::tr("menu.files")) {
            return;
        }
        self.peek_gen += 1;
        self.peek = Some(Peek {
            key,
            gen_id: self.peek_gen,
            closed: false,
            card: None,
            tool: None,
        });
        self.begin(preview, fresh, cx);
        if keys && self.peek_on() {
            self.keys = Keys::Peek;
        }
    }

    fn card(&mut self, kind: &'static str, path: &str, act: Option<(String, CardAct)>) {
        let (name, dir) = split(path);
        if let Some(p) = &mut self.peek {
            p.card = Some(Card {
                kind,
                name,
                dir,
                act,
            });
        }
    }

    fn begin(&mut self, preview: Preview, fresh: bool, cx: &mut Context<Self>) {
        let mine = self.peek_gen;
        match preview {
            Preview::Folder(path) => {
                let shown = path.display().to_string();
                self.card(
                    "folder",
                    &shown,
                    Some((i18n::tr("menu.showInFileManager").into(), CardAct::Folder(path))),
                );
            }
            Preview::Diff {
                wt,
                branch,
                base,
                file,
                wait,
            } => {
                let title = file.clone().unwrap_or_else(|| all_changes(base.as_deref()));
                let path = format!("{}/{title}", wt.display());
                if wait && !fresh {
                    // Landing on the row shows the card. Enter runs the diff.
                    return self.card(
                        "diff",
                        &path,
                        Some((i18n::tr("menu.reviewChanges").into(), CardAct::Diff)),
                    );
                }
                self.card("diff", &path, None);
                if self.remote() {
                    return self.remote_diff(wt, file, title, branch, cx);
                }
                let (dir, one) = (wt.clone(), file.clone());
                self.bg(
                    cx,
                    move || -> Result<Launch, String> {
                        use skiff_core::open::DiffPlan;
                        if !dir.is_dir() {
                            return Err(i18n::arg("gpui.worktreeGone", "path", &dir.display()));
                        }
                        let open = skiff_core::config::client::load()
                            .map_err(|e| e.to_string())?
                            .open;
                        match skiff_core::open::plan_diff(&dir, one.as_deref(), &open)
                            .map_err(|e| format!("{e:#}"))?
                        {
                            DiffPlan::Shell(script) => Ok(shell(&script, &dir, "diff")),
                            DiffPlan::Render(render) => {
                                // The `skiff` CLI of this build, beside this client.
                                let cli = std::env::current_exe()
                                    .map_err(|e| e.to_string())?
                                    .with_file_name("skiff");
                                if !cli.is_file() {
                                    return Err(i18n::arg("gpui.cliGone", "path", &cli.display()));
                                }
                                let label = render
                                    .renderer
                                    .first()
                                    .and_then(|r| Path::new(r).file_name())
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_default();
                                let plan =
                                    serde_json::to_string(&render).map_err(|e| e.to_string())?;
                                Ok(Launch {
                                    command: cli.display().to_string(),
                                    args: vec!["open-with".into(), "render".into(), plan],
                                    cwd: dir,
                                    program: label,
                                    render: true,
                                    desktop_app: false,
                                })
                            }
                        }
                    },
                    move |this, plan, cx| {
                        if !this.peek_live(mine) {
                            return;
                        }
                        match plan {
                            Ok(launch) => this.run_tool("diff", title, branch, launch, cx),
                            Err(e) => this.error = Some(e),
                        }
                    },
                );
            }
            Preview::File(path) => {
                // Cover the panes before the setting is known, without an action yet.
                let shown = path.display().to_string();
                self.card("file", &shown, None);
                let file = path.clone();
                self.bg(
                    cx,
                    move || -> Result<Planned, String> {
                        let open = skiff_core::config::client::load()
                            .map_err(|e| e.to_string())?
                            .open;
                        let command = skiff_core::open::command_for(&file, &open);
                        let app = command
                            .as_deref()
                            .and_then(|c| c.split_whitespace().next())
                            .and_then(|c| Path::new(c).file_name())
                            .and_then(|c| c.to_str())
                            .unwrap_or(i18n::tr("gpui.defaultApp"))
                            .to_owned();
                        let cwd = file.parent().unwrap_or(Path::new("/")).to_owned();
                        let peek = skiff_core::open::previews_file(&file, &open);
                        Ok(match skiff_core::open::plan_file(&file, &open) {
                            skiff_core::open::Plan::Run(script) if peek => {
                                Planned::Tool(script, cwd)
                            }
                            _ => Planned::App(app),
                        })
                    },
                    move |this, plan, cx| {
                        if !this.peek_live(mine) {
                            return;
                        }
                        let (name, dir) = split(&shown);
                        match plan {
                            Ok(Planned::Tool(script, cwd)) => {
                                this.run_tool("file", name, dir, shell(&script, &cwd, "file"), cx)
                            }
                            // Selection starts terminal tools only. An app waits for an explicit open.
                            Ok(Planned::App(app)) => this.card(
                                "file",
                                &shown,
                                Some((i18n::arg("peek.openIn", "app", &app), CardAct::Open(path))),
                            ),
                            Err(e) => this.error = Some(e),
                        }
                    },
                );
            }
        }
    }

    /// The preview leaves the screen: a file tool parks, other commands end, apps run on.
    pub fn end_preview(&mut self) {
        let Some(mut p) = self.peek.take() else {
            return;
        };
        if let Some(tool) = p.tool.take() {
            self.retire(tool);
        }
        if self.keys == Keys::Peek {
            self.keys = self.keys_after_peek(&p.key);
        }
    }

    /// Esc, the Esc button, Close pane: the preview closes, its command ends,
    /// the row stays current. Enter on the row shows it again.
    pub fn close_preview(&mut self) {
        let Some(p) = &mut self.peek else { return };
        if p.closed {
            return;
        }
        p.closed = true;
        p.card = None;
        let key = p.key.clone();
        if let Some(tool) = p.tool.take() {
            self.drop_tool(tool);
        }
        if self.keys == Keys::Peek {
            self.keys = self.keys_after_peek(&key);
        }
    }

    /// A command that ends closes: a diff leaves its card, a card with an
    /// action stays, and with neither the preview closes.
    fn close_tool(&mut self, hold: bool) {
        let Some(p) = &mut self.peek else { return };
        let Some(tool) = p.tool.take() else { return };
        let preview = self.previews.borrow().get(&p.key).cloned();
        if let (Some(Preview::Diff { wt, base, file, .. }), false) =
            (&preview, p.card.as_ref().is_some_and(|c| c.act.is_some()))
        {
            let title = file.clone().unwrap_or_else(|| all_changes(base.as_deref()));
            let (name, dir) = split(&format!("{}/{title}", wt.display()));
            let words = if file.is_some() {
                i18n::tr("menu.showDiff")
            } else {
                i18n::tr("menu.reviewChanges")
            };
            p.card = Some(Card {
                kind: "diff",
                name,
                dir,
                act: Some((words.into(), CardAct::Diff)),
            });
        }
        let stays = p.card.as_ref().is_some_and(|c| c.act.is_some());
        if !stays {
            p.closed = true;
            p.card = None;
            let key = p.key.clone();
            if self.keys == Keys::Peek {
                self.keys = self.keys_after_peek(&key);
            }
        }
        if hold {
            // An app with its own window runs on. Its session goes when it exits.
            if let Some(id) = tool.session {
                self.released.insert(id);
            }
        } else {
            self.drop_tool(tool);
        }
    }

    /// A command whose preview is gone: an editor parks and keeps what it
    /// holds, a shown command ends, one still starting runs on as an app.
    fn retire(&mut self, mut tool: Tool) {
        if tool.kind == "file" && tool.interactive && !tool.exited && !tool.render {
            tool.shown = false;
            self.parked.insert(tool.request.clone(), tool);
        } else {
            self.drop_tool(tool);
        }
    }

    /// Keeps what the next run needs to show its tools again: the editor on
    /// screen, the parked ones, and the last run's not shown yet.
    pub fn peek_save(&self) {
        if self.remote() {
            return;
        }
        let open = self
            .peek
            .as_ref()
            .and_then(|p| p.tool.as_ref())
            .filter(|t| t.kind == "file" && t.interactive && !t.exited && !t.render);
        let mut kept: Vec<[String; 3]> = open
            .into_iter()
            .chain(self.parked.values())
            .filter_map(|t| Some([t.session.clone()?, t.request.clone(), t.program.clone()]))
            .collect();
        kept.extend(self.orphans.iter().map(|(request, (session, program))| {
            [session.clone(), request.clone(), program.clone()]
        }));
        kept.sort();
        let text = serde_json::to_string(&kept).unwrap_or_default();
        if self.peek_saved.replace(text.clone()) != text {
            crate::store::queue("peek_tools".into(), (!kept.is_empty()).then_some(text));
        }
    }

    /// The parked tool of a session, by its request.
    fn parked_of(&self, id: &str) -> Option<String> {
        self.parked
            .iter()
            .find(|(_, t)| t.session.as_deref() == Some(id))
            .map(|(k, _)| k.clone())
    }

    /// Takes a command down. A shown one ends; one still hidden is an app that runs on.
    fn drop_tool(&mut self, tool: Tool) {
        let Some(id) = tool.session else { return };
        if tool.shown || tool.exited || tool.render || tool.interactive {
            self.tools.retain(|s| s.info.id != id);
            self.send(Command::Kill(vec![id]));
        } else {
            self.released.insert(id);
        }
    }

    /// Enter on the row or the card: the card's action runs; a tool takes the keys.
    pub fn enter_preview(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &self.peek else { return };
        if p.closed {
            // A closed preview starts again.
            let key = p.key.clone();
            return self.start_preview(Some(key), true, true, cx);
        }
        let shown = p.tool.as_ref().is_some_and(|t| t.shown);
        let act = p.card.as_ref().and_then(|c| c.act.clone());
        match act {
            Some((_, act)) if !shown => self.card_act(act, cx),
            _ => self.keys = Keys::Peek,
        }
    }

    fn card_act(&mut self, act: CardAct, cx: &mut Context<Self>) {
        match act {
            CardAct::Folder(path) => self.reveal_path(path, false, cx),
            CardAct::Diff => {
                let key = self.peek.as_ref().map(|p| p.key.clone());
                self.start_preview(key, true, true, cx);
            }
            CardAct::Open(path) => self.open_path(path, cx),
        }
    }

    /// Shift+Enter, a double-click, the card's button, a menu's Open: opens
    /// the file over the current row, as Settings › Open with says.
    pub fn open_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.local_only(i18n::tr("menu.files")) {
            return;
        }
        // Its own generation: a reply still due for the row's preview shows nothing.
        self.peek_gen += 1;
        let mine = self.peek_gen;
        match &mut self.peek {
            Some(p) if !p.closed => p.gen_id = mine,
            _ => {
                // The row that owns the closed preview keeps the new one.
                let key = self
                    .peek
                    .as_ref()
                    .map(|p| p.key.clone())
                    .or_else(|| self.current.clone())
                    .unwrap_or_default();
                self.end_preview();
                self.peek = Some(Peek {
                    key,
                    gen_id: mine,
                    closed: false,
                    card: None,
                    tool: None,
                });
                self.peek_row = self.current.clone();
            }
        }
        let file = path.clone();
        self.bg(
            cx,
            move || -> Result<Option<Launch>, String> {
                let open = skiff_core::config::client::load()
                    .map_err(|e| e.to_string())?
                    .open;
                match skiff_core::open::plan_file(&file, &open) {
                    skiff_core::open::Plan::Run(script) => {
                        let cwd = file.parent().unwrap_or(Path::new("/"));
                        let mut launch = shell(&script, cwd, "file");
                        launch.desktop_app = !skiff_core::open::previews_file(&file, &open)
                            && Self::opens_window(&script);
                        Ok(Some(launch))
                    }
                    skiff_core::open::Plan::Default => skiff_core::open::open_default(&file)
                        .map(|_| None)
                        .map_err(|_| {
                            let name = file.file_name().unwrap_or_default().to_string_lossy();
                            i18n::arg("peek.noApp", "title", &name)
                        }),
                }
            },
            move |this, opened, cx| {
                if !this.peek_live(mine) {
                    return;
                }
                let shown = path.display().to_string();
                let (name, dir) = split(&shown);
                match opened {
                    Ok(Some(launch)) => this.run_tool("file", name, dir, launch, cx),
                    Ok(None) => this.settle(),
                    Err(e) => {
                        this.settle();
                        this.error = Some(e);
                    }
                }
            },
        );
    }

    /// An Open that shows nothing here leaves no empty preview: only a card with an action stays.
    fn settle(&mut self) {
        let Some(p) = &mut self.peek else { return };
        if p.tool.is_some() || p.card.as_ref().is_some_and(|c| c.act.is_some()) {
            return;
        }
        p.closed = true;
        p.card = None;
        let key = p.key.clone();
        if self.keys == Keys::Peek {
            self.keys = self.keys_after_peek(&key);
        }
    }

    // ---- Commands ----

    /// Starts a command for the preview. A shell command starts hidden. The
    /// diff runner shows at once.
    fn run_tool(
        &mut self,
        kind: &'static str,
        title: String,
        dir: String,
        launch: Launch,
        cx: &mut Context<Self>,
    ) {
        let mine = self.peek_gen;
        let request = format!(
            "{kind}\n{title}\n{dir}\n{}\n{}\n{}",
            launch.command,
            launch.args.join("\n"),
            launch.cwd.display()
        );
        let Some(p) = &mut self.peek else { return };
        if p.closed {
            return;
        }
        if p.tool
            .as_ref()
            .is_some_and(|t| t.request == request && !t.exited)
        {
            return;
        }
        if let Some(old) = p.tool.take() {
            self.retire(old);
        }
        // A tool parked for this file shows again, with what it holds.
        if let Some(mut saved) = self.parked.remove(&request) {
            saved.shown = true;
            if let Some(p) = &mut self.peek {
                p.tool = Some(saved);
            }
            return;
        }
        // So does a tool the last run of this client left running.
        if let Some((session, program)) = self.orphans.remove(&request) {
            let runs = self
                .tool_screen(&session)
                .is_some_and(|i| !self.tools[i].exited);
            if runs {
                if let Some(p) = &mut self.peek {
                    p.tool = Some(Tool {
                        request,
                        session: Some(session),
                        kind,
                        title,
                        dir,
                        program,
                        render: false,
                        shown: true,
                        exited: false,
                        interactive: true,
                        got: true,
                        desktop_app: false,
                        gone: false,
                        top: false,
                    });
                }
                return;
            }
        }
        // A command that starts at the wrong height puts a diff's first lines
        // out of sight: before the first preview draws, use the grid it would have.
        let (cols, rows) = self.peek_grid.unwrap_or(self.peek_guess);
        let spec = SessionSpec {
            label: launch.program.clone(),
            role: Role::Task,
            cwd: Some(launch.cwd),
            command: Some(launch.command),
            args: launch.args,
            peek: true,
            peek_owner: Some(self.peek_owner.clone()),
            cols,
            rows,
            ..Default::default()
        };
        if let Some(p) = &mut self.peek {
            p.tool = Some(Tool {
                request,
                session: None,
                kind,
                title,
                dir,
                program: launch.program,
                render: launch.render,
                shown: launch.render,
                exited: false,
                interactive: false,
                got: false,
                desktop_app: launch.desktop_app,
                gone: false,
                top: kind == "diff",
            });
        }
        self.send(Command::Peek(Box::new(spec), mine));
        if launch.render {
            return;
        }
        // Still hidden and still running by then: an app with its own window.
        let route = self.hosts.generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(APP_AFTER).await;
            let _ = this.update(cx, |view, cx| {
                let hidden = view.hosts.generation == route
                    && view.peek_live(mine)
                    && view
                        .peek
                        .as_ref()
                        .and_then(|p| p.tool.as_ref())
                        .is_some_and(|t| !t.shown && !t.exited);
                if hidden {
                    view.close_tool(true);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// skiffd started the command of preview `mine`, or refused.
    pub fn peek_started(&mut self, mine: u64, started: Result<SessionInfo, String>) {
        let info = match started {
            Ok(info) => info,
            Err(e) => {
                if self.peek_live(mine) {
                    self.close_tool(false);
                    self.error = Some(e);
                }
                return;
            }
        };
        let id = info.id.clone();
        let interactive = info.interactive;
        let ended = info.state == SessionState::Done;
        if self.tool_screen(&id).is_none() {
            self.tools.push(Screen::new(info));
        }
        let ours = self.peek_live(mine)
            && self
                .peek
                .as_ref()
                .and_then(|p| p.tool.as_ref())
                .is_some_and(|t| t.session.is_none());
        if !ours {
            // The row changed meanwhile: this one runs on its own. A tool has no screen left.
            if interactive || ended {
                self.send(Command::Kill(vec![id]));
            } else {
                self.released.insert(id);
            }
            return;
        }
        if let Some(t) = self.peek.as_mut().and_then(|p| p.tool.as_mut()) {
            t.session = Some(id.clone());
        }
        self.tool_changed(&id);
    }

    /// A peek session's record or output changed.
    pub fn tool_changed(&mut self, id: &str) {
        let Some(i) = self.tool_screen(id) else {
            return;
        };
        let (interactive, ended, code) = {
            let s = &self.tools[i];
            (
                s.info.interactive,
                s.exited || s.info.state == SessionState::Done,
                s.info.exit_code,
            )
        };
        let ours = self
            .peek
            .as_ref()
            .and_then(|p| p.tool.as_ref())
            .is_some_and(|t| t.session.as_deref() == Some(id));
        if !ours {
            // A parked tool that ended goes. So does an app let go, and a stray.
            let parked = self.parked_of(id);
            let orphan = self
                .orphans
                .iter()
                .find(|(_, (session, _))| session == id)
                .map(|(request, _)| request.clone());
            if ended && let Some(request) = &orphan {
                self.orphans.remove(request);
            }
            if ended
                && (parked.is_some()
                    || orphan.is_some()
                    || self.released.remove(id)
                    || (!self.live() && self.tools[i].info.peek_owner.is_none()))
            {
                if let Some(request) = parked {
                    self.parked.remove(&request);
                }
                self.tools.retain(|s| s.info.id != id);
                self.send(Command::Kill(vec![id.to_owned()]));
            }
            return;
        }
        let printed = self.tools[i].printed();
        let missing = self.tools[i].not_found();
        let Some(tool) = self.peek.as_mut().and_then(|p| p.tool.as_mut()) else {
            return;
        };
        if interactive && !tool.interactive {
            // It took the terminal: a terminal tool. The peek shows.
            tool.interactive = true;
            tool.shown = true;
        }
        if !ended || tool.exited {
            return;
        }
        // The state can change before the exit code comes. The code, or the
        // session's removal, ends the wait.
        if code.is_none() && !tool.gone {
            return;
        }
        tool.exited = true;
        let ok = matches!(code, Some(0) | None);
        // A tool that took the terminal is done with it, and it cleared up
        // after itself. Nothing printed and no error: an app took the file.
        if tool.desktop_app && !tool.shown && code == Some(0)
            || tool.interactive && code == Some(0) && !printed
            || !tool.shown && ok && !tool.got && !printed
        {
            return self.close_tool(false);
        }
        // `sh` could not find the program: name it.
        if code == Some(127) {
            let name = missing.unwrap_or_else(|| tool.program.clone());
            self.close_tool(false);
            self.error = Some(i18n::arg("peek.notFound", "name", &name));
            self.tool_fault = self.error.clone();
            return;
        }
        // It printed and exited: the output shows until a key.
        tool.shown = true;
        let program = &tool.program;
        // Only a code from the program blames the program. The diff runner
        // names the stage that failed.
        let line = match (code, tool.render) {
            (None, _) | (Some(130), true) => {
                i18n::tr("peek.ended").into()
            }
            (Some(90), true) => i18n::tr("peek.gitFailed").into(),
            (Some(91), true) => i18n::tr("peek.folderGone").into(),
            (Some(92), true) => {
                i18n::arg("peek.signaled", "program", &program)
            }
            (Some(126), true) => i18n::arg("peek.cannotRun", "program", &program),
            (Some(0), _) => i18n::tr("peek.pressKey").to_owned(),
            (Some(code), _) => {
                i18n::fill(i18n::tr("peek.exited"), &[("program", &program.to_string()), ("code", &code.to_string())])
            }
        };
        self.tools[i].feed(format!("\r\n\x1b[2m{line}\x1b[0m").as_bytes(), None);
        self.keep_top(id);
    }

    /// Output came for a peek session.
    pub fn tool_fed(&mut self, id: &str) {
        if let Some(t) = self
            .peek
            .as_mut()
            .and_then(|p| p.tool.as_mut())
            .filter(|t| t.session.as_deref() == Some(id))
        {
            t.got = true;
        }
        self.keep_top(id);
    }

    /// A diff stays at its first line while it prints, until the person scrolls.
    fn keep_top(&mut self, id: &str) {
        let top = self
            .peek
            .as_ref()
            .and_then(|p| p.tool.as_ref())
            .is_some_and(|t| t.top && t.session.as_deref() == Some(id));
        if top && let Some(i) = self.tool_screen(id) {
            self.tools[i].term.scroll_display(Scroll::Top);
        }
    }

    /// The person scrolled the command on screen: it stays where they leave it.
    fn let_go_top(&mut self) {
        if let Some(t) = self.peek.as_mut().and_then(|p| p.tool.as_mut()) {
            t.top = false;
        }
    }

    /// A peek session left skiffd. Output on screen stays until a key: its
    /// screen is kept while the preview shows it.
    pub fn tool_removed(&mut self, id: &str) {
        self.released.remove(id);
        let ours = self
            .peek
            .as_ref()
            .and_then(|p| p.tool.as_ref())
            .is_some_and(|t| t.session.as_deref() == Some(id));
        if !ours {
            if let Some(request) = self.parked_of(id) {
                self.parked.remove(&request);
            }
            self.tools.retain(|s| s.info.id != id);
            return;
        }
        if let Some(i) = self.tool_screen(id) {
            self.tools[i].exited = true;
            self.tools[i].info.state = SessionState::Done;
        }
        if let Some(t) = self.peek.as_mut().and_then(|p| p.tool.as_mut()) {
            t.gone = true;
        }
        self.tool_changed(id);
    }

    // ---- Keys ----

    /// A key while the preview has the keys. False: the key types a character.
    pub fn peek_key(&mut self, key: &str, k: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = k.modifiers;
        let plain = !m.control && !m.alt && !m.platform && !m.shift;
        let p_work = self
            .peek
            .as_ref()
            .is_some_and(|p| crate::ledger::is_work_key(&p.key));
        let Some(i) = self.shown_tool() else {
            // A card: Esc closes it, Enter runs its button, Space folds the row.
            match key {
                "escape" if plain => self.close_preview(),
                "enter" if plain => self.enter_preview(cx),
                "space" if plain && p_work => self.work_fold(None, cx),
                "space" if plain => self.fold_current(None),
                _ => {}
            }
            return true;
        };
        let (exited, interactive) = self
            .peek
            .as_ref()
            .and_then(|p| p.tool.as_ref())
            .map_or((true, false), |t| (t.exited, t.interactive));
        if exited {
            // After the command ends, any key closes the peek.
            if !matches!(key, "shift" | "control" | "alt" | "platform") {
                self.close_tool(false);
            }
            return true;
        }
        // Esc closes a diff or printed output. A tool that took the terminal keeps Esc.
        if key == "escape" && plain && !interactive {
            self.close_preview();
            return true;
        }
        if crate::input::page(&mut self.tools[i], k) {
            self.let_go_top();
            return true;
        }
        let app_cursor = self.tools[i].term.mode().contains(TermMode::APP_CURSOR);
        match crate::input::encode(k, app_cursor) {
            Some(bytes) => {
                self.peek_type(bytes, false);
                true
            }
            None => false,
        }
    }

    /// Before the first preview draws: the grid of its terminal in the
    /// panes' area, with the same metrics as the drawn one.
    pub fn guess_peek_grid(&mut self, window: &gpui::Window) {
        if self.peek_grid.is_some() {
            return;
        }
        let (w, h) = self.area_size(window);
        let pad = 8. * self.font_px / crate::screen::FONT_SIZE;
        // The preview's head is 40px high, over the terminal's padding.
        let body = gpui::Bounds::new(
            gpui::point(px(0.), px(0.)),
            gpui::size(px(w), px((h - 40. - 2. * pad).max(0.))),
        );
        let grid =
            crate::screen::grid_in(body, &self.face, self.font_px, self.font_px, window);
        self.peek_guess = (grid.0, grid.1);
    }

    /// The text selected in the command on screen.
    pub fn peek_selection(&self) -> Option<String> {
        self.tools[self.shown_tool()?].selected_text()
    }

    /// The wheel over the command, as a terminal takes it: a program that
    /// reads the mouse gets the wheel, a full-screen program gets arrow
    /// keys, and printed output scrolls.
    fn peek_wheel(&mut self, e: &ScrollEvent) {
        let Some(i) = self.shown_tool() else { return };
        self.let_go_top();
        let s = &mut self.tools[i];
        let Some(bytes) = s.scroll(e, self.dragging.as_ref() == Some(&s.info.id)) else {
            return;
        };
        if let Err(e) =
            self.connection
                .client
                .keys_now(&s.info.id, bytes, false)
        {
            self.error = Some(e.to_string());
        }
    }

    /// Bytes for the command on screen.
    pub fn peek_type(&mut self, bytes: Vec<u8>, paste: bool) {
        let Some(i) = self.shown_tool() else { return };
        let s = &mut self.tools[i];
        if s.exited || bytes.is_empty() {
            return;
        }
        s.term.selection = None;
        s.term.scroll_display(Scroll::Bottom);
        if let Some(t) = self.peek.as_mut().and_then(|p| p.tool.as_mut()) {
            t.top = false;
        }
        if let Err(e) =
            self.connection
                .client
                .keys_now(&s.info.id, bytes, paste)
        {
            self.error = Some(e.to_string());
        }
    }

    // ---- The view ----

    /// A preview's head. `dark`: over a command's terminal, which is dark under every theme.
    fn peek_head(
        &self,
        kind: &str,
        title: &str,
        dir: &str,
        dark: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        // A tool that took the terminal keeps Esc: the keycap names Close pane.
        let keycap = if self
            .peek
            .as_ref()
            .and_then(|p| p.tool.as_ref())
            .is_some_and(|t| t.shown && t.interactive && !t.exited)
        {
            crate::ui::key_label("w")
        } else {
            "Esc".to_owned()
        };
        let pc = self.project_color(self.current_project().and_then(|i| self.projects.get(i)));
        div()
            .relative()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .pl(px(16.))
            .text_size(px(12.))
            .text_color(rgb(t.text_2))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(2.))
                    .bg(rgb(pc)),
            )
            .child(
                div()
                    .flex_none()
                    .font_family("JetBrains Mono")
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(if dark && t.light {
                        mix(pc, 0xffffff, 0.4)
                    } else {
                        pc
                    }))
                    .child(kind.to_uppercase()),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family("JetBrains Mono")
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(if dark { COLORS.ansi[15] } else { t.text }))
                    .child(title.to_owned()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family("JetBrains Mono")
                    .text_color(rgb(if dark { COLORS.ansi[8] } else { t.text_3 }))
                    .child(dir.to_owned()),
            )
            .child(
                Button::new("peek-esc")
                    .focusable(false)
                    .accessibility_label(i18n::tr("peek.close"))
                    .line_height(phi())
                    .mr(px(12.))
                    .px(px(6.))
                    .h(px(20.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(t.rule_strong))
                    .bg(rgb(t.bg_raised))
                    .font_family("JetBrains Mono")
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .hover(|s| s.border_color(rgb(t.text_3)).text_color(rgb(t.text)))
                    .child(keycap)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_preview();
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    /// The preview over the panes, or none.
    pub fn peek_view(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.tokens;
        let p = self.peek.as_ref().filter(|p| !p.closed)?;
        let frame = || {
            div()
                .id("peek")
                .size_full()
                .flex()
                .flex_col()
                .bg(rgb(t.bg_deep))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.keys = Keys::Peek;
                        cx.notify();
                    }),
                )
        };
        if let (Some(tool), Some(i)) = (&p.tool, self.shown_tool()) {
            let s = &self.tools[i];
            let colors = COLORS;
            let id = s.info.id.clone();
            let view = cx.entity();
            let surface = canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| {
                    view.update(cx, |this, cx| {
                        let Some(i) = this.tool_screen(&id) else {
                            return;
                        };
                        let face = this.face.clone();
                        let size = this.font_px;
                        let grid = this.tools[i].measure(bounds, &face, size, this.font_px, window);
                        this.peek_grid = Some((grid.0, grid.1));
                        let owner = this.owns_grid(&id);
                        this.tools[i].fit_grid(grid, owner, &this.connection.commands);
                        // A new size can move the view: a diff goes back to its first line.
                        this.keep_top(&id);
                        let typing = this.focused_terminal(&id);
                        this.tools[i].paint(typing, &face, &colors, window, cx);
                        if this.keys == Keys::Peek && !this.marked.is_empty() {
                            this.tools[i].paint_preedit(this.marked.clone(), face, &colors, window, cx);
                        }
                    });
                },
            )
            .size_full();
            let down = s.info.id.clone();
            return Some(
                frame()
                    .bg(rgb(COLORS.bg))
                    .child(self.peek_head(tool.kind, &tool.title, &tool.dir, true, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .py(px(8. * self.font_px / crate::screen::FONT_SIZE))
                            .child(surface)
                            .map(|d| self.terminal_mouse(d, down, true, cx))
                            .id("peek-body")
                            .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                                this.peek_wheel(e);
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
        }
        if let Some((title, dir, body)) = self.remote_diff_view(p.gen_id, cx) {
            return Some(
                frame()
                    .child(self.peek_head("diff", &title, &dir, false, cx))
                    .child(body)
                    .into_any_element(),
            );
        }
        if let Some((title, body)) = self.ledger_result_view(p.gen_id) {
            return Some(
                frame()
                    .child(self.peek_head("file", &title, "", false, cx))
                    .child(body)
                    .into_any_element(),
            );
        }
        let card = p.card.as_ref()?;
        let pc = self.project_color(self.current_project().and_then(|i| self.projects.get(i)));
        let body = div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(14.));
        let body = match &card.act {
            None => body,
            Some((label, _)) => {
                // A keycap you can click, with the action under it.
                let (first, rest) = match label.split_once(' ') {
                    Some((first, rest)) => (first.to_owned(), format!(" {rest}")),
                    None => (label.clone(), String::new()),
                };
                let lit = self.keys == Keys::Peek;
                body.child(
                    Button::new("peek-key")
                        .focusable(false)
                        .accessibility_label("Enter")
                        .line_height(phi())
                        .relative()
                        .w(px(144.))
                        .h(px(56.))
                        .justify_start()
                        .items_end()
                        .px(px(12.))
                        .pb(px(12.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(rgb(if lit { t.text } else { t.text_3 }))
                        .border_b_4()
                        .bg(rgb(t.bg_panel))
                        .font_family("JetBrains Mono")
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(13.))
                        .text_color(rgb(t.text))
                        .cursor_pointer()
                        .hover(|s| s.border_color(rgb(t.text)).bg(rgb(t.bg_raised)))
                        .child("Enter")
                        .child(
                            svg()
                                .path(icons::path("enter"))
                                .absolute()
                                .top(px(8.))
                                .right(px(12.))
                                .size(px(16.))
                                .text_color(rgb(pc)),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            let act = this
                                .peek
                                .as_ref()
                                .and_then(|p| p.card.as_ref())
                                .and_then(|c| c.act.clone());
                            if let Some((_, act)) = act {
                                this.card_act(act, cx);
                            }
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .flex()
                        .text_size(px(13.))
                        .text_color(rgb(t.text_2))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(t.text))
                                .child(first),
                        )
                        .child(rest),
                )
            }
        };
        Some(
            frame()
                .child(self.peek_head(card.kind, &card.name, &card.dir, false, cx))
                .child(body)
                .into_any_element(),
        )
    }
}
