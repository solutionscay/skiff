//! The theme of a session and of a group, as `sessionThemeMenu` and
//! `groupThemeMenu` of `appearance/themes.ts` do them: the theme dialog of
//! `theme_picker.rs` with the cards of the level above first. A session's own theme
//! replaces its project's. A group theme sets the theme of each member
//! session. skiffd keeps a session's theme with the session.
use crate::i18n;
use gpui::{Context, Pixels, Point, Window};

use crate::{
    Workspace,
    theme_picker::Scope,
    ui::{Act, Entry, Item, item},
};

impl Workspace {
    /// The Session theme… item of a session's menus.
    pub(crate) fn theme_item(&self, id: &str) -> Entry {
        Entry::Item(item(
            "tools-sparkles",
            i18n::tr("cmd.sessionTheme"),
            Some("x"),
            Act::SessionTheme(id.to_owned()),
        ))
    }

    /// The Group theme… item of a group's menu.
    pub(crate) fn group_theme_item(&self, gid: &str) -> Entry {
        Entry::Item(Item {
            disabled: !self.connection.groups.iter().any(|g| {
                g.id == gid && g.layout.sessions().iter().any(|id| self.find(id).is_some())
            }),
            ..item(
                "tools-sparkles",
                i18n::tr("menu.groupTheme"),
                Some("x"),
                Act::GroupTheme(gid.to_owned()),
            )
        })
    }

    /// The theme key acts on the highlighted row, as the menu key does: a
    /// session row gets its own theme, and a group row every session in it.
    /// On another row, the project theme. With no row, the focused session.
    pub fn theme_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        _: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> Option<Act> {
        match act {
            Act::SessionTheme(id) => self.session_theme_menu(&id),
            Act::GroupTheme(gid) => self.group_theme_menu(&gid),
            Act::SetSessionTheme(ids, theme) => self.set_session_theme(ids, theme, cx),
            act => return Some(act),
        }
        None
    }

    /// Session theme: this session only.
    fn session_theme_menu(&mut self, id: &str) {
        let Some(i) = self.find(id) else { return };
        let now = self.screens[i].info.theme.clone();
        let title = i18n::arg("theme.sessionTitle", "name", &self.screens[i].name());
        let words = i18n::tr("theme.sessionScope");
        self.theme_dialog(title, words, vec![id.to_owned()], now);
    }

    /// Group theme: every session in the group. The theme they share is active.
    fn group_theme_menu(&mut self, gid: &str) {
        let Some(g) = self.connection.groups.iter().find(|g| g.id == gid) else {
            return;
        };
        let ids = g.layout.sessions();
        let title = i18n::arg("theme.groupTitle", "name", &g.name);
        let mut own = ids
            .iter()
            .filter_map(|id| self.find(id))
            .map(|i| self.screens[i].info.theme.clone());
        let first = own.next().flatten();
        let shared = if own.all(|t| t == first) { first } else { None };
        let words = i18n::tr("theme.groupScope");
        self.theme_dialog(title, words, ids, shared);
    }

    /// The theme dialog for sessions. The first card is the level above:
    /// the theme of the first session's project, else the app's.
    fn theme_dialog(
        &mut self,
        title: String,
        words: &'static str,
        ids: Vec<String>,
        now: Option<String>,
    ) {
        let above = ids
            .iter()
            .find_map(|id| self.find(id))
            .and_then(|i| self.session_place(&self.screens[i].info))
            .and_then(|p| self.project_themes.get(&self.projects[p.project].name))
            .cloned()
            .or_else(|| self.ground.app_id().map(str::to_owned));
        self.open_theme_pick(
            title,
            words,
            i18n::tr("theme.sameAsProject"),
            above,
            now,
            Scope::Sessions(ids),
        );
    }

    /// SessionUpdated applies the theme after skiffd accepts it. `None`:
    /// the project's theme again.
    fn set_session_theme(
        &mut self,
        ids: Vec<String>,
        theme: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = &theme {
            self.learn_theme(id);
        }
        // A session can end while the menu is open: only those here now.
        let ids: Vec<String> = ids
            .into_iter()
            .filter(|id| self.find(id).is_some())
            .collect();
        if ids.is_empty() {
            self.error = Some(i18n::tr("gpui.noSessions").into());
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
                    this.error = Some(i18n::arg("theme.sessionTitle", "name", e));
                }
            },
        );
    }
}
