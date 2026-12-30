//! Terminal ownership is per Host and PTY, across GPUI processes.
use std::{
    collections::HashMap,
    fs::File,
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
    time::Duration,
};

use alacritty_terminal::term::TermMode;
use gpui::{Context, Window};
use skiff_core::protocol::InputOrigin;

use crate::{GridSize, Keys, Screen, Workspace, daemon::Command};

#[derive(Default)]
pub(crate) struct Terminals {
    focus: Option<(u64, String)>,
    pub(crate) marked_selection: std::ops::Range<usize>,
    owners: HashMap<(u64, String), Owner>,
    retry: bool,
}

struct Owner {
    path: PathBuf,
    front: Option<File>,
    standby: Option<File>,
}

fn claim(path: &std::path::Path) -> Option<File> {
    let file = File::options().create(true).write(true).open(path).ok()?;
    file.try_lock().ok()?;
    Some(file)
}

impl Owner {
    fn new(host: &str, id: &str) -> Self {
        let mut hash = DefaultHasher::new();
        (host, id).hash(&mut hash);
        let dir = skiff_core::socket::runtime_dir().join("skiff/terminals");
        let _ = std::fs::create_dir_all(&dir);
        Self {
            path: dir.join(format!("{:016x}", hash.finish())),
            front: None,
            standby: None,
        }
    }

    // A blurred window can answer if no window is active. Hold the standby
    // lock across events so two blurred clients cannot answer in sequence.
    fn update(&mut self, active: bool) {
        if active {
            self.standby = None;
            if self.front.is_none() {
                self.front = claim(&self.path);
            }
        } else {
            self.front = None;
            if self.standby.is_none() {
                self.standby = claim(&self.path.with_extension("standby"));
            }
        }
    }
}

impl Workspace {
    pub(crate) fn terminal_covered(&self) -> bool {
        self.find.is_some() || self.terminal_input_blocked()
    }

    // Find can stay open after its field gives the keys back to a pane.
    fn terminal_input_blocked(&self) -> bool {
        self.daemon_blocks_input()
            || self.renaming.is_some()
            || self.confirm.is_some()
            || self.ctx.is_some()
            || self.bar.is_some()
            || self.info.is_some()
            || self.images.is_some()
            || self.palette.is_some()
            || self.input_focus.is_some()
            || self.prompt.is_some()
            || self.color.is_some()
            || self.opacity.is_some()
            || self.editing.is_some()
            || self.theme_pick.is_some()
            || self.avatar.is_some()
            || self.settings.is_some()
            || self.mission.open
    }

    pub(crate) fn terminal_accepts_text(&self) -> bool {
        if self.terminal_input_blocked() || self.hosts.down {
            return false;
        }
        match self.keys {
            Keys::Peek => self.shown_tool().is_some(),
            Keys::Terminal => !self.peek_on() && self.active.is_some(),
            Keys::Tree => {
                let row = self
                    .current
                    .as_deref()
                    .and_then(|r| r.strip_prefix("session:"));
                !self.peek_on() && row.is_some() && row == self.active.as_deref()
            }
            Keys::Slot(_) | Keys::Ledger | Keys::Children => false,
        }
    }

    fn terminal_target(&self, window: &Window) -> Option<String> {
        if !self.foreground
            || !self.focus.is_focused(window)
            || self.hosts.down
            || self.terminal_covered()
        {
            return None;
        }
        match self.keys {
            Keys::Terminal if !self.peek_on() => self.active.clone(),
            Keys::Peek => self.shown_tool().map(|i| self.tools[i].info.id.clone()),
            _ => None,
        }
    }

    fn report_focus(&mut self, id: &str, focused: bool) {
        if self.hosts.down {
            return;
        }
        let Some(s) = self
            .screens
            .iter_mut()
            .chain(&mut self.tools)
            .find(|s| s.info.id == id)
        else {
            return;
        };
        s.cursor_visible = true;
        if !s.exited && s.term.mode().contains(TermMode::FOCUS_IN_OUT) {
            let bytes = if focused { b"\x1b[I" } else { b"\x1b[O" };
            if let Err(e) =
                self.connection
                    .client
                    .input_now(id, bytes.to_vec(), false, InputOrigin::Terminal)
            {
                self.error = Some(e.to_string());
            }
        }
    }

    pub(crate) fn sync_terminals(&mut self, window: &Window, cx: &mut Context<Self>) {
        let route = self.hosts.generation;
        let mut ids = self
            .maximized
            .clone()
            .map(|id| vec![id])
            .unwrap_or_else(|| self.shown_ids());
        if let Some(i) = self.shown_tool() {
            ids.push(self.tools[i].info.id.clone());
        }
        if self.hosts.down {
            ids.clear();
        }
        let target = self
            .terminal_target(window)
            .filter(|id| ids.contains(id))
            .map(|id| (route, id));
        if self.terminals.focus != target {
            if let Some((old, id)) = self.terminals.focus.take() {
                self.with_host(old, |v| v.report_focus(&id, false));
            }
            if let Some((_, id)) = &target {
                self.report_focus(id, true);
            }
            self.terminals.focus = target;
        }
        self.terminals
            .owners
            .retain(|(r, id), _| *r == route && ids.contains(id));
        let mut retry = false;
        let host = self
            .connection
            .identity
            .as_ref()
            .map_or(self.socket.as_str(), |x| x.as_str());
        for id in ids {
            let entry = self.terminals.owners.entry((route, id.clone()));
            let owner = entry.or_insert_with(|| {
                // A pane shown again gets a new fit, even at its previous bounds.
                if let Some(s) = self
                    .screens
                    .iter_mut()
                    .chain(&mut self.tools)
                    .find(|s| s.info.id == id)
                {
                    s.yielded = None;
                    s.requested = None;
                    s.pending_sizes.clear();
                    s.retry_resize = false;
                }
                Owner::new(host, &id)
            });
            owner.update(self.foreground);
            retry |= self.foreground && owner.front.is_none();
        }
        if retry && !self.terminals.retry {
            self.terminals.retry = true;
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let _ = this.update(cx, |v, cx| {
                    v.terminals.retry = false;
                    cx.notify();
                });
            })
            .detach();
        }
    }

    pub(crate) fn focused_terminal(&self, id: &str) -> bool {
        self.terminals
            .focus
            .as_ref()
            .is_some_and(|(r, s)| *r == self.hosts.generation && s == id)
    }

    pub(crate) fn owns_grid(&self, id: &str) -> bool {
        self.foreground
            && self
                .terminals
                .owners
                .get(&(self.hosts.generation, id.to_owned()))
                .is_some_and(|o| o.front.is_some())
    }

    pub(crate) fn owns_reply(&mut self, id: &str) -> bool {
        if self.hosts.background || self.hosts.down {
            return false;
        }
        let Some(owner) = self
            .terminals
            .owners
            .get_mut(&(self.hosts.generation, id.to_owned()))
        else {
            return false;
        };
        owner.update(self.foreground);
        owner.front.is_some() || (owner.standby.is_some() && claim(&owner.path).is_some())
    }

    pub(crate) fn blink(&mut self, cx: &mut Context<Self>) {
        let Some((route, id)) = &self.terminals.focus else {
            return;
        };
        if *route != self.hosts.generation {
            return;
        }
        if let Some(s) = self
            .screens
            .iter_mut()
            .chain(&mut self.tools)
            .find(|s| s.info.id == *id)
            && !s.exited
            && s.term.mode().contains(TermMode::SHOW_CURSOR)
        {
            s.cursor_visible = !s.cursor_visible;
            cx.notify();
        }
    }
}

impl Screen {
    pub(crate) fn observe_size(&mut self, info: skiff_core::session::SessionInfo) {
        let size = GridSize(info.cols, info.rows).usable();
        let changed = (self.info.cols, self.info.rows) != (info.cols, info.rows);
        self.info = info;
        // A window drag can queue another fit before the first echo arrives.
        if let Some(i) = self.pending_sizes.iter().position(|s| *s == size) {
            self.pending_sizes.drain(..=i);
            if self.requested.is_some() {
                return;
            }
        }
        if self.requested.is_none() {
            self.follow_size();
        } else if changed && self.requested != Some(size) {
            // Another client changed the PTY. Wait for a real fit or activation.
            self.yielded = self.requested;
            self.follow_size();
        }
    }

    pub(crate) fn fit_grid(
        &mut self,
        size: GridSize,
        owner: bool,
        commands: &async_channel::Sender<Command>,
    ) {
        if self.yielded != Some(size) {
            self.yielded = None;
        }
        let owner = owner && self.yielded.is_none();
        self.fit = (!owner || self.exited).then_some(size);
        if !owner || self.exited || self.requested == Some(size) || self.retry_resize {
            return;
        }
        if commands
            .try_send(Command::Resize(self.info.id.clone(), size.0, size.1))
            .is_ok()
        {
            self.resize_grid(size);
            self.pending_sizes.push_back(size);
            self.requested = Some(size);
        }
    }
}
