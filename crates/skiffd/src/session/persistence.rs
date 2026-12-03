use super::{SessionPool, SavedSession, Workspace, SessionSpec, Arc, Path, SAVE_DELAY};
use super::groups::prune;
use crate::{paths, workspace};
use skiff_core::config::SKIPPER;
use skiff_core::protocol::WorkspaceLoad;

impl SessionPool {
    /// Every group and session as they stand. Exited sessions count: their
    /// panes are still in the layout.
    fn workspace(&self) -> Workspace {
        let groups = self.groups.lock().unwrap();
        let sessions = self.sessions.read().unwrap();
        let mut saved: Vec<SavedSession> = sessions
            .values()
            .map(|s| s.info.lock().unwrap())
            // A peek tool lasts as long as the app's peek.
            .filter(|info| !info.peek)
            .map(|info| SavedSession::from(&*info))
            .collect();
        saved.sort_by(|a, b| a.id.cmp(&b.id));
        Workspace {
            groups: groups.clone(),
            sessions: saved,
        }
    }

    /// How this daemon's start loaded the workspace.
    pub fn workspace_load(&self) -> WorkspaceLoad {
        match self.load_error.lock().unwrap().clone() {
            Some(error) => WorkspaceLoad::Failed { error },
            None => WorkspaceLoad::Loaded,
        }
    }

    /// Writes the workspace file. After a failed load it writes nothing: the
    /// file still names the lost sessions, and a new file would make the next
    /// start a healthy one, with those sessions closed.
    fn save(&self) -> anyhow::Result<()> {
        let _one = self.saving.lock().unwrap();
        if self.load_error.lock().unwrap().is_some() {
            return Ok(());
        }
        workspace::save(&paths::state(), &self.workspace())
    }

    /// The saver's write. It takes its copy of the workspace under the
    /// reload gate and writes the file outside it, so a write that stalls
    /// holds no request (#333). While a reload runs it writes nothing: the
    /// reload saves on its own.
    fn save_quiet(&self) -> anyhow::Result<()> {
        let _one = self.saving.lock().unwrap();
        let ws = {
            let Some(_quiet) = self.quiet() else { return Ok(()) };
            if self.load_error.lock().unwrap().is_some() {
                return Ok(());
            }
            self.workspace()
        };
        workspace::save(&paths::state(), &ws)
    }

    /// Writes the workspace file now. On shutdown, so the last changes count.
    pub fn save_now(&self) {
        if let Err(e) = self.save() {
            tracing::warn!("save workspace: {e:#}");
        }
    }

    /// Writes the workspace file after changes, at most once per `SAVE_DELAY`.
    pub fn spawn_saver(self: &Arc<Self>) {
        let pool = self.clone();
        tokio::spawn(async move {
            loop {
                pool.dirty.notified().await;
                tokio::time::sleep(SAVE_DELAY).await;
                let pool = pool.clone();
                // A reload saves on its own. It waits for a save that runs, so it never execs halfway through one.
                let saved = tokio::task::spawn_blocking(move || pool.save_quiet()).await;
                if let Ok(Err(e)) = saved {
                    tracing::warn!("save workspace: {e:#}");
                }
            }
        });
    }

    /// Brings back the saved groups, and each saved session as a shell in its
    /// folder under its old id, so the layouts still point at it. A session
    /// that cannot start ends as a kill would: it leaves its groups, and it is
    /// closed. A failed load is a file that cannot be read or parsed, or a file
    /// with saved sessions of which none starts: that says more about this
    /// start than about the sessions.
    pub fn restore(self: &Arc<Self>) {
        self.restore_from(&paths::state());
    }

    pub(super) fn restore_from(self: &Arc<Self>, file: &Path) {
        let ws = match workspace::load(file) {
            Ok(ws) => ws,
            Err(e) => {
                tracing::error!("restore workspace: {e:#}. The file stays as it is until skiffd restarts");
                *self.load_error.lock().unwrap() = Some(format!("{e:#}"));
                return;
            }
        };
        let mut groups = ws.groups;
        let mut restored = 0;
        let mut first_error = None;
        // A Skipper a fleet Skipper took over was due to end at its next
        // idle, and a restored pane starts as an idle shell: it ends now.
        let (retired, sessions): (Vec<_>, Vec<_>) = ws.sessions.into_iter().partition(|s| s.retiring);
        for saved in &retired {
            tracing::info!("session {} retired before skiffd stopped: not restored", saved.id);
            prune(&mut groups, &saved.id, &saved.cwd);
        }
        let total = sessions.len();
        // At most one coordinator, whatever the file holds.
        let mut coordinator = false;
        // At most one Skipper per scope, too.
        let mut scopes = std::collections::HashSet::new();
        let marks: Vec<(bool, Option<String>)> = sessions
            .iter()
            .map(|saved| {
                let first = saved.coordinator && !coordinator;
                coordinator |= first;
                (first, saved.skipper.clone().filter(|p| !first && !p.trim().is_empty() && scopes.insert(p.clone())))
            })
            .collect();
        let words = skipper_words();
        for (saved, (first, skipper)) in sessions.into_iter().zip(marks) {
            // A worktree removed meanwhile: start in the home folder instead.
            let cwd = saved.cwd.is_dir().then(|| saved.cwd.clone());
            // An unmarked pane does not keep a Skipper's name: the one whose
            // mark another Skipper of its scope keeps, and one restored
            // unmarked (#339) while its scope's marked Skipper runs.
            let name = saved.name.clone().filter(|n| {
                skipper.is_some()
                    || !saved.skipper.iter().chain(scopes.iter()).any(|scope| skipper_shaped(n, scope, &words))
            });
            let spec = SessionSpec {
                label: String::new(),
                name,
                role: saved.role,
                cwd,
                command: None,
                args: Vec::new(),
                cols: saved.cols,
                rows: saved.rows,
                coordinator: first,
                skipper,
                ..Default::default()
            };
            match self.spawn(spec, Some(saved.id.clone())) {
                Ok(_) => {
                    restored += 1;
                    if saved.theme.is_some() {
                        let _ = self.set_theme(&saved.id, saved.theme);
                    }
                    if let Some(s) = self.get(&saved.id) {
                        let mut info = s.info.lock().unwrap();
                        info.resume = saved.was.clone();
                        info.was = saved.was;
                        info.agent_exit = saved.agent_exit;
                    }
                }
                Err(e) => {
                    tracing::error!("restore session {}: {e:#}", saved.id);
                    first_error.get_or_insert_with(|| format!("{e:#}"));
                    prune(&mut groups, &saved.id, &saved.cwd);
                }
            }
        }
        // Drop panes whose session was never saved.
        {
            let sessions = self.sessions.read().unwrap();
            for g in groups.iter_mut() {
                for id in g.layout.sessions() {
                    if !skiff_core::group::is_slot(&id) && !sessions.contains_key(&id) {
                        prune(std::slice::from_mut(g), &id, Path::new(""));
                    }
                }
            }
        }
        match first_error {
            Some(first) if restored == 0 => {
                let first = first.split_whitespace().collect::<Vec<_>>().join(" ");
                let which = if total == 1 { "the 1 saved session".to_string() } else { format!("all {total} saved sessions") };
                tracing::error!("{which} failed to start. The file stays as it is until skiffd restarts");
                *self.load_error.lock().unwrap() = Some(format!("{which} failed to start, the first with: {first}"));
            }
            // The load is good. These sessions no longer exist, so their tasks
            // close, and the next save drops their entries.
            Some(_) => tracing::error!("{} of {total} saved sessions failed to start. They are closed", total - restored),
            None => {}
        }
        tracing::info!("restored {} groups and {restored} sessions from {}", groups.len(), file.display());
        *self.groups.lock().unwrap() = groups;
    }
}

/// The words a Skipper's session name ends with: the one from Settings, and
/// the default.
fn skipper_words() -> Vec<String> {
    let word = skiff_core::config::load().unwrap_or_default().skiff_agent.skipper_word();
    let mut words = vec![word, SKIPPER.to_string()];
    words.dedup();
    words
}

/// `name` is the Skipper name of `scope`: its project or fleet, then a
/// Skipper word ("gesher Skipper", "Harbor Skipper").
pub(super) fn skipper_shaped(name: &str, scope: &str, words: &[String]) -> bool {
    let base = scope.strip_prefix("fleet:").unwrap_or(scope);
    words.iter().any(|w| name.strip_prefix(base).and_then(|r| r.strip_prefix(' ')) == Some(w.as_str()))
}
