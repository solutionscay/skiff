//! Remember the last view by Host identity. Only the daemon stores group layouts.
use crate::{Keys, Workspace, store};
use serde_json::{Value, json};
use skiff_core::{group::is_slot, session::SessionState};
use std::cmp::Reverse;

pub(super) const HOST: &str = "skiff.focusedHost";

#[derive(Default)]
pub(super) struct Places {
    initial: bool,
    pub ready: bool,
    pub wanted: Option<String>,
    focused: Option<String>,
    last: Option<(String, Place)>,
}

#[derive(Default, PartialEq)]
pub(super) struct Place {
    project: Option<String>,
    session: Option<String>,
    group: Option<String>,
    picked: bool,
    project_row: bool,
    tree: bool,
    slot: Option<String>,
    split: String,
    maximize: bool,
    focus: bool,
}

impl Place {
    fn load(host: &str) -> Option<Self> {
        let text = store::get(&format!("skiff.place.{host}"))?;
        let saved: Value = serde_json::from_str(&text).ok()?;
        let word = |key: &str| saved[key].as_str().map(str::to_owned);
        Some(Self {
            project: word("project"),
            session: word("session"),
            group: word("group"),
            project_row: saved["project_row"] == true,
            picked: saved["picked"] == true,
            tree: saved["tree"] == true,
            slot: word("slot"),
            split: word("split").unwrap_or_default(),
            maximize: saved["maximize"] == true,
            focus: saved["focus"] == true,
        })
    }

    fn save(&self, host: &str) {
        let text = json!({
            "project": self.project,
            "session": self.session,
            "group": self.group,
            "picked": self.picked,
            "project_row": self.project_row,
            "tree": self.tree,
            "slot": self.slot,
            "split": self.split,
            "maximize": self.maximize,
            "focus": self.focus,
        }).to_string();
        store::queue(format!("skiff.place.{host}"), Some(text));
    }
}

impl Workspace {
    pub(crate) fn restore_initial_place(&mut self) {
        if !self.hosts.places.initial {
            self.hosts.places.initial = true;
            self.restore_place(None);
        }
        // Projects arrive after the session inventory.
        if self.connection.projects_loaded && !self.hosts.down
            && let Some(name) = self.current.as_deref().and_then(|r| r.strip_prefix("project:"))
            && !self.projects.iter().any(|p| p.name == name)
        {
            self.current = self.active.as_ref().map(|id| format!("session:{id}"));
        }
    }

    pub(super) fn place_snapshot(&self) -> Place {
        Place {
            project: self.selected_project.clone(),
            session: self.active.clone(),
            group: self.group.clone(),
            picked: self.current.as_deref().and_then(|r| r.strip_prefix("group:"))
                .is_some_and(|id| self.group.as_deref() == Some(id)),
            project_row: self.current.as_deref().is_some_and(|r| r.starts_with("project:")),
            tree: self.keys == Keys::Tree,
            slot: match &self.keys {
                Keys::Slot(id) => Some(id.clone()),
                _ => None,
            },
            split: self.ledger.saved.clone(),
            maximize: self.maximized.is_some(),
            focus: self.focus_mode,
        }
    }

    pub(crate) fn save_place(&mut self) {
        if !self.hosts.places.ready || self.hosts.down || self.hosts.background
            || self.connection.hung || self.connection.client.is_closed()
        {
            return;
        }
        let Some(id) = &self.connection.identity else { return };
        let host = id.as_str();
        let place = self.place_snapshot();
        let places = &mut self.hosts.places;
        let previous = places.last.as_ref().filter(|(last, _)| last == host);
        if let Some((_, saved)) = previous
            && (saved.session != place.session || saved.group != place.group)
        {
            // A new pick while the saved remote Host connects takes precedence.
            places.wanted = None;
        }
        if places.wanted.is_none() && places.focused.as_deref() != Some(host) {
            store::queue(HOST.into(), Some(host.to_owned()));
            places.focused = Some(host.to_owned());
        }
        if previous.is_none_or(|(_, saved)| *saved != place) {
            place.save(host);
            places.last = Some((host.to_owned(), place));
        }
    }

    fn first_session(&self) -> Option<String> {
        self.screens.iter().map(|s| &s.info).min_by_key(|s| {
            let rank = match s.state {
                SessionState::Waiting => 0,
                SessionState::Idle if s.unread => 1,
                SessionState::Working => 2,
                SessionState::Idle => 3,
                SessionState::Done => 4,
            };
            (rank, Reverse(s.last_output_at), s.id.as_str())
        }).map(|s| s.id.clone())
    }

    /// Reconcile only after both inventories arrived. On reconnect, use the
    /// live view, including any picks that have not reached a frame yet.
    pub(super) fn restore_place(&mut self, prior: Option<Place>) {
        // A reconnect can repeat before the user picks a pane. Neither the
        // group's focus nor the startup default is an input target then.
        if self.awaiting_selection {
            return;
        }
        let reconnect = prior.is_some();
        let saved = prior.or_else(|| Place::load(self.connection.identity.as_ref()?.as_str()))
            .unwrap_or_default();
        let session = saved.session.as_deref().filter(|id| self.find(id).is_some());
        let group = self.connection.groups.iter().find(|g| {
            Some(&g.id) == saved.group.as_ref()
                && g.layout.sessions().iter().any(|id| is_slot(id) || self.find(id).is_some())
        });
        let row = self.current.clone();
        let keys = self.keys.clone();
        if let Some(g) = group.filter(|_| saved.picked || session.is_none() || saved.slot.is_some()) {
            let members = g.layout.sessions();
            let gid = g.id.clone();
            self.active = None;
            self.show_group(&gid);
            if let Some(id) = session
                && members.iter().any(|member| member == id)
            {
                self.select(id);
            }
            if let Some(slot) = saved.slot.filter(|id| is_slot(id) && members.contains(id)) {
                self.keys = Keys::Slot(slot);
            }
        } else if let Some(id) = session {
            self.show_session(id);
            self.keys = if saved.tree { Keys::Tree } else { Keys::Terminal };
        } else {
            self.group = None;
            self.active = None;
            self.current = None;
            self.keys = Keys::Terminal;
            if let Some(id) = self.first_session() {
                self.show_session(&id);
            }
        }
        if reconnect {
            // The tree cursor can move independently of the focused pane.
            if let Some(ref key) = row
                && !key.starts_with("group:")
                && key.strip_prefix("session:").is_none_or(|id| self.find(id).is_some())
                && (keys == Keys::Tree || !key.starts_with("session:"))
            {
                self.current = row;
                self.keys = keys;
            } else if session.is_some() && self.active.as_deref() == session
                && matches!(keys, Keys::Peek | Keys::Ledger)
            {
                self.keys = keys;
            }
        } else {
            if let Some(project) = saved.project {
                if saved.project_row && saved.tree {
                    self.current = Some(format!("project:{project}"));
                    self.keys = Keys::Tree;
                }
                self.selected_project = Some(project);
            }
            if session.is_some() && self.active.as_deref() == session {
                self.ledger.saved = saved.split;
                if saved.maximize {
                    self.maximized = self.active.clone();
                }
                self.focus_mode = saved.focus;
                self.seen = self.shown_ids();
            }
        }
    }
}
