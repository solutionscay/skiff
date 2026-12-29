//! The theme of a session and of a group, as `sessionThemeMenu` and
//! `groupThemeMenu` of `appearance/themes.ts` do them. A session's own theme
//! replaces its project's. A group theme sets the theme of each member
//! session. skiffd keeps a session's theme with the session.
use gpui::{Context, Pixels, Point, Window};

use crate::{
    Workspace,
    ui::{Act, CtxMenu, Entry, Item, item},
};

impl Workspace {
    /// The Session theme… item of a session's menus.
    pub(crate) fn theme_item(&self, id: &str) -> Entry {
        Entry::Item(Item {
            disabled: self.tree_read_only(),
            ..item(
                "tools-sparkles",
                "Session theme…",
                Some("x"),
                Act::SessionTheme(id.to_owned()),
            )
        })
    }

    /// The Group theme… item of a group's menu.
    pub(crate) fn group_theme_item(&self, gid: &str) -> Entry {
        Entry::Item(Item {
            disabled: self.tree_read_only()
                || !self.connection.groups.iter().any(|g| {
                    g.id == gid && g.layout.sessions().iter().any(|id| self.find(id).is_some())
                }),
            ..item(
                "tools-sparkles",
                "Group theme…",
                Some("x"),
                Act::GroupTheme(gid.to_owned()),
            )
        })
    }

    /// The theme key acts on the highlighted row, as the menu key does: a
    /// session row gets its own theme, and a group row every session in it.
    /// On another row, the project theme. With no row, the focused session.
    pub fn theme_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tree_read_only() {
            return;
        }
        let row = self.current.clone();
        let session = match &row {
            Some(r) => r.strip_prefix("session:").map(str::to_owned),
            None => self.active.clone(),
        };
        let act = if let Some(id) = session.filter(|id| self.find(id).is_some()) {
            Act::SessionTheme(id)
        } else if let Some(gid) = row.as_deref().and_then(|r| r.strip_prefix("group:")) {
            Act::GroupTheme(gid.to_owned())
        } else if let Some(name) = self.key_project() {
            Act::ProjectTheme(name)
        } else {
            return;
        };
        self.run(act, window, cx);
    }

    /// The acts of this module. `None`: the act ran.
    pub(crate) fn theme_act(
        &mut self,
        act: Act,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> Option<Act> {
        match act {
            Act::SessionTheme(id) => self.session_theme_menu(&id, at),
            Act::GroupTheme(gid) => self.group_theme_menu(&gid, at),
            Act::SetSessionTheme(ids, theme) => self.set_session_theme(ids, theme, cx),
            act => return Some(act),
        }
        None
    }

    /// Session theme: this session only. The first row is the level above.
    fn session_theme_menu(&mut self, id: &str, at: Point<Pixels>) {
        let Some(i) = self.find(id) else { return };
        let now = self.screens[i].info.theme.clone();
        let title = format!("Session theme: {}", self.screens[i].name());
        self.theme_menu(title, vec![id.to_owned()], now, at);
    }

    /// Group theme: every session in the group. The theme they share is lit.
    fn group_theme_menu(&mut self, gid: &str, at: Point<Pixels>) {
        let Some(g) = self.connection.groups.iter().find(|g| g.id == gid) else {
            return;
        };
        let ids = g.layout.sessions();
        let title = format!("Group theme: {}", g.name);
        let mut own = ids
            .iter()
            .filter_map(|id| self.find(id))
            .map(|i| self.screens[i].info.theme.clone());
        let first = own.next().flatten();
        let shared = if own.all(|t| t == first) { first } else { None };
        self.theme_menu(title, ids, shared, at);
    }

    fn theme_menu(
        &mut self,
        title: String,
        ids: Vec<String>,
        now: Option<String>,
        at: Point<Pixels>,
    ) {
        let place = ids
            .iter()
            .find_map(|id| self.find(id))
            .and_then(|i| self.session_place(&self.screens[i].info));
        let pc = self.project_color(place.map(|p| &self.projects[p.project]));
        let row = |id: Option<&str>, label: &str| {
            Entry::Item(Item {
                icon: (id == now.as_deref()).then_some("indicators-check"),
                glyph: false,
                flip: false,
                label: label.to_owned(),
                hint: String::new(),
                key: None,
                danger: false,
                disabled: false,
                act: Act::SetSessionTheme(ids.clone(), id.map(str::to_owned)),
            })
        };
        let themes = skiff_core::theme::list();
        let mut entries = vec![row(None, "Same as project"), Entry::Sep];
        entries.extend(themes.iter().map(|t| row(Some(&t.id), &t.name)));
        let lit = themes
            .iter()
            .position(|t| Some(&t.id) == now.as_ref())
            .map_or(0, |i| i + 2);
        self.menu = None;
        self.ctx = Some(CtxMenu {
            title,
            entries,
            at,
            lit,
            pc,
            filter: true,
            ..Default::default()
        });
    }

    /// SessionUpdated applies the theme after skiffd accepts it. `None`:
    /// the project's theme again.
    fn set_session_theme(
        &mut self,
        ids: Vec<String>,
        theme: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.tree_read_only() {
            return;
        }
        if let Some(id) = &theme {
            self.learn_theme(id);
        }
        // A session can end while the menu is open: only those here now.
        let ids: Vec<String> = ids
            .into_iter()
            .filter(|id| self.find(id).is_some())
            .collect();
        if ids.is_empty() {
            self.error = Some("No sessions to theme".into());
            return;
        }
        self.bg_client(
            cx,
            move |client| async move {
                let mut fault = None;
                for id in &ids {
                    if let Err(e) = client.set_session_theme(id, theme.clone()).await {
                        fault = Some(format!("{e:#}"));
                    }
                }
                fault
            },
            |this, fault: Option<String>, _| {
                if let Some(e) = fault {
                    this.error = Some(format!("Session theme: {e}"));
                }
            },
        );
    }
}
