//! Fleets: the head of a fleet in the tree with its menu, the fleet a
//! project sits in, and the Skipper items of the project and fleet menus.
//! `workspace/sectionRows.ts`, `menus/fleet.ts` and `menus/skipper.ts` of
//! the desktop app.
use gpui::{
    AnyElement, AppContext, ClickEvent, Context, FontWeight, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, ParentElement, Pixels, Point, SharedString,
    StatefulInteractiveElement, Styled, base::Button, div, phi, prelude::FluentBuilder, px, rgb,
    svg,
};
use skiff_client::skipper;
use skiff_core::session::{SessionInfo, SessionState};

use crate::{
    Keys, Workspace, icons,
    prompt::{Ask, Prompt},
    tree::rgba_of,
    ui::{Act, Confirm, Entry, Item, item},
};

/// The name field under a new fleet's head.
pub const NAME: &str = "fleet.name";

/// The fold key of a section head. The Projects head, with no fleet, is `fleet:`.
pub fn section_key(fleet: Option<&str>) -> String {
    format!("fleet:{}", fleet.unwrap_or_default())
}

impl Workspace {
    /// The fleets now, for the picker.
    fn fleet_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .projects
            .iter()
            .filter_map(|p| p.fleet.clone())
            .collect();
        names.sort();
        names.dedup();
        names
    }

    fn fleet_members(&self, fleet: &str) -> Vec<String> {
        self.projects
            .iter()
            .filter(|p| p.fleet.as_deref() == Some(fleet))
            .map(|p| p.name.clone())
            .collect()
    }

    /// A fleet that hides its projects still shows the sessions that need a
    /// look: each one that waits, and the one on screen. The rest are
    /// hidden, and the head counts them. The fleet Skipper has its own row.
    pub fn hidden_split(&self, projects: &[usize]) -> (Vec<usize>, usize) {
        let (mut shown, mut hidden) = (Vec::new(), 0);
        for (i, s) in self.screens.iter().enumerate() {
            let s = &s.info;
            let here = self
                .session_place(s)
                .is_some_and(|pl| projects.contains(&pl.project));
            if !here
                || s.skipper
                    .as_deref()
                    .is_some_and(|k| k.starts_with("fleet:"))
            {
                continue;
            }
            let row = format!("session:{}", s.id);
            if s.state == SessionState::Waiting
                || self.active.as_deref() == Some(s.id.as_str())
                || self.current.as_deref() == Some(row.as_str())
            {
                shown.push(i);
            } else {
                hidden += 1;
            }
        }
        (shown, hidden)
    }

    /// A section head: Projects, or a fleet. A click folds or opens it. A
    /// fleet's head has its menu and the + that adds a project to it.
    /// `alone`: nothing under it, so no chevron and no fold.
    pub fn section_head(
        &self,
        fleet: Option<&str>,
        hidden: Option<usize>,
        alone: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let key = section_key(fleet);
        let open = !self.folds.contains(&key);
        let current = self.current.as_deref() == Some(key.as_str());
        if !alone {
            self.note_row(&key);
            self.foldable.borrow_mut().insert(key.clone());
        }
        let ringed = self.ringed(&key);
        let label = fleet.unwrap_or("Projects").to_owned();
        let group = SharedString::from(format!("head-{key}"));
        let button = |id: String, icon: &'static str| {
            div()
                .id(SharedString::from(id))
                .w(px(32.))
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
                        .text_color(rgb(t.text_3)),
                )
        };
        let (fold_key, menu_name, add_name, show_name) = (
            key.clone(),
            fleet.map(str::to_owned),
            fleet.map(str::to_owned),
            fleet.map(str::to_owned),
        );
        let remote = self.remote();
        div()
            .id(SharedString::from(format!("head:{key}")))
            .group(group.clone())
            .when_some(self.head_drag(fleet), |d, drag| {
                let (ink, ground, name) = (t.text, t.bg_raised, label.clone());
                let words = self.drop_label.clone();
                d.on_drag(drag, move |_, _, _, cx| {
                    cx.new(|_| crate::drag::Ghost {
                        name: name.clone(),
                        label: words.clone(),
                        ink,
                        ground,
                    })
                })
            })
            .on_drag_move::<crate::drag::TreeDrag>({
                let (own, head) = (key.clone(), fleet.map(str::to_owned));
                cx.listener(
                    move |this, e: &gpui::DragMoveEvent<crate::drag::TreeDrag>, _, cx| {
                        let b = e.bounds;
                        if b.contains(&e.event.position) {
                            let at = f32::from(e.event.position.y - b.origin.y)
                                / f32::from(b.size.height).max(1.);
                            let drag = e.drag(cx).clone();
                            this.tree_drop = this.drop_on_head(&drag, head.as_deref(), at);
                            cx.notify();
                        } else if this.tree_drop.as_ref().is_some_and(|d| d.key == own) {
                            this.tree_drop = None;
                            cx.notify();
                        }
                    },
                )
            })
            .on_drop(cx.listener(|this, drag: &crate::drag::TreeDrag, _, cx| {
                this.release_drop(drag, cx);
                cx.notify();
            }))
            .when_some(
                self.tree_drop.clone().filter(|d| d.key == key),
                |d, drop| match drop.mark {
                    crate::drag::Mark::Before => d.border_t_2().border_color(rgb(t.working)),
                    crate::drag::Mark::After => d.border_b_2().border_color(rgb(t.working)),
                    crate::drag::Mark::Into => d.border_2().border_color(rgb(t.text)),
                },
            )
            .flex()
            .items_center()
            .flex_none()
            .h(px(28.))
            .mt(px(12.))
            .pl(px(12.))
            .text_size(px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(t.text_3))
            .when(current, |d| {
                d.border_l_2().border_color(rgb(t.sel_bar)).pl(px(10.))
            })
            .when(ringed, |d| d.border_t_1().border_b_1())
            .child(
                div()
                    .id(SharedString::from(format!("fold:{key}")))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .when(!alone, |d| d.cursor_pointer())
                    .child(div().min_w_0().truncate().child(label))
                    // Folded, the chevron stays. Open, it shows under the pointer.
                    .when(!alone, |d| {
                        d.child(
                            svg()
                                .path(icons::path("chevron"))
                                .size(px(12.))
                                .flex_none()
                                .text_color(rgb(t.text_dim))
                                .when(!open, |s| {
                                    s.with_transformation(gpui::Transformation::rotate(
                                        gpui::radians(-std::f32::consts::FRAC_PI_2),
                                    ))
                                })
                                .when(open, |s| {
                                    s.invisible().group_hover(group.clone(), |s| s.visible())
                                }),
                        )
                    })
                    .when(!alone, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            if !this.folds.remove(&fold_key) {
                                this.folds.insert(fold_key.clone());
                            }
                            this.current = Some(fold_key.clone());
                            this.keys = Keys::Tree;
                            cx.notify();
                        }))
                    }),
            )
            // A fleet that hides its projects counts the sessions out of sight. A click shows them.
            .when_some(hidden.zip(show_name), |d, (n, name)| {
                d.child(
                    Button::new(SharedString::from(format!("hidden:{key}")))
                        .focusable(false)
                        .accessibility_label(format!("Show {n} hidden projects"))
                        .line_height(phi())
                        .px(px(8.))
                        .h_full()
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .font_family("JetBrains Mono")
                        .text_color(rgb(t.text_dim))
                        .hover(|s| s.text_color(rgb(t.text)))
                        .child(format!("· {n}"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_fleet_hidden(&name, false);
                            cx.notify();
                        })),
                )
            })
            // The ⋯ opens the fleet's menu: the same items as a right-click.
            .when_some(menu_name, |d, name| {
                let right = name.clone();
                d.child(
                    button(format!("more:{key}"), "more")
                        .when(!current, |b| {
                            b.invisible().group_hover(group.clone(), |s| s.visible())
                        })
                        .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                            this.fleet_menu(&name, e.position());
                            cx.notify();
                        })),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        this.fleet_menu(&right, e.position);
                        cx.notify();
                    }),
                )
            })
            .when(!remote, |d| {
                let fleet_head = fleet.is_some();
                d.child(
                    button(format!("add:{key}"), "plus")
                        .when(!fleet_head, |b| {
                            self.tip(
                                b.relative()
                                    .role(gpui::Role::Button)
                                    .aria_label("Add project"),
                                "Add project",
                            )
                        })
                        .when(fleet_head && !current, |b| {
                            b.invisible().group_hover(group.clone(), |s| s.visible())
                        })
                        .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                            // From a fleet's +: the project goes into the fleet.
                            this.add_to_fleet = add_name.clone();
                            this.add_project_menu(e.position(), cx);
                            cx.notify();
                        })),
                )
            })
            .into_any_element()
    }

    /// What a press on a head drags: a fleet with its projects. The Projects head drags nothing.
    fn head_drag(&self, fleet: Option<&str>) -> Option<crate::drag::TreeDrag> {
        let fleet = fleet?;
        if self.remote() || self.projects.len() < 2 {
            return None;
        }
        Some(crate::drag::TreeDrag {
            projects: self.fleet_members(fleet),
            fleet: Some(fleet.to_owned()),
        })
    }

    /// The field under a new fleet's head closes. `keep`: Enter or a click
    /// away, which keep what the field holds. Esc keeps the "Fleet N" name.
    /// A name another fleet has stays in the field after Enter, with a line
    /// that says so; after a click away, the fleet keeps its name.
    pub fn name_fleet_done(&mut self, keep: bool, blur: bool, cx: &mut Context<Self>) {
        let Some((name, _)) = self.naming_fleet.clone() else {
            return;
        };
        let next = self.input_text(NAME).trim().to_owned();
        let taken = next != name
            && self
                .projects
                .iter()
                .any(|p| p.fleet.as_ref() == Some(&next));
        if keep && taken && !blur {
            self.naming_fleet = Some((
                name,
                Some(format!("A fleet named {next} exists. Use another name.")),
            ));
            self.input_focus = Some(NAME.to_owned());
            return;
        }
        self.naming_fleet = None;
        self.inputs_clear(NAME);
        if self.input_focused(NAME) {
            self.input_focus = None;
        }
        self.current = Some(section_key(Some(&name)));
        self.keys = Keys::Tree;
        if !keep || taken || next.is_empty() || next == name {
            return;
        }
        self.rename_fleet(name, next, cx);
    }

    /// The name field of a fleet a drop just made, under its head.
    pub fn fleet_name_box(
        &self,
        fleet: &str,
        window: &gpui::Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let t = self.tokens;
        let (name, fault) = self.naming_fleet.as_ref()?;
        if name != fleet {
            return None;
        }
        Some(
            div()
                .id("fleet-name-box")
                .occlude()
                .shadow_lg()
                .p(px(8.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .rounded(px(6.))
                .bg(rgb(t.bg_raised))
                .border_1()
                .border_color(rgb(t.rule_strong))
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(t.text_3))
                        .child("FLEET NAME"),
                )
                .child(
                    div()
                        .id("fleet-name-field")
                        .h(px(28.))
                        .flex()
                        .items_center()
                        .px(px(8.))
                        .rounded(px(4.))
                        .bg(rgb(t.bg))
                        .border_1()
                        .border_color(rgb(t.rule_strong))
                        .child(self.input_el(
                            NAME,
                            crate::inputs::Look {
                                mono: false,
                                size: 13.,
                                medium: false,
                            },
                            t.text,
                            "",
                            window,
                            cx,
                        )),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(if fault.is_some() {
                            t.error_text
                        } else {
                            t.text_dim
                        }))
                        .child(
                            fault
                                .clone()
                                .unwrap_or_else(|| "Enter or a click away keeps it.".into()),
                        ),
                )
                .into_any_element(),
        )
    }

    pub fn fleet_hidden(&self, fleet: &str) -> bool {
        self.fleets_hidden.contains(fleet)
    }

    /// Hide projects / Show projects in the fleet menu.
    pub fn set_fleet_hidden(&mut self, fleet: &str, hide: bool) {
        if hide {
            self.fleets_hidden.insert(fleet.to_owned());
        } else {
            self.fleets_hidden.remove(fleet);
        }
        let mut list: Vec<&str> = self.fleets_hidden.iter().map(String::as_str).collect();
        list.sort_unstable();
        crate::store::set("fleets_hidden", Some(&list.join("\n")));
    }

    // ---- Skippers ----

    /// The Skipper the start menus offer first: Open fleet Skipper while the
    /// fleet's runs, Open project Skipper while the project's runs, else
    /// Start project Skipper.
    pub fn skipper_start_item(&self, project: &str) -> Option<Item> {
        let p = self.projects.iter().find(|p| p.name == project)?;
        let runs = self.skipper_of(project).is_some();
        let fleet = p
            .fleet
            .as_deref()
            .map(|f| format!("fleet:{f}"))
            .filter(|scope| !runs && self.skipper_of(scope).is_some());
        let (label, scope) = match fleet {
            Some(scope) => ("Open fleet Skipper", scope),
            None if runs => ("Open project Skipper", project.to_owned()),
            None => ("Start project Skipper", project.to_owned()),
        };
        Some(Item {
            disabled: self.skipper_of(&scope).is_none() && (self.remote() || p.error.is_some()),
            ..item("tools-sparkles", label, None, self.skipper_action(scope))
        })
    }

    // Opening a Skipper must never start a replacement if it exits while the menu is open.
    fn skipper_action(&self, scope: String) -> Act {
        match self.skipper_of(&scope) {
            Some(i) => Act::Show(self.screens[i].info.id.clone()),
            None => Act::SkipperStart(scope),
        }
    }

    /// Stop project Skipper…, while one runs.
    pub fn skipper_stop_item(&self, scope: &str) -> Option<Item> {
        self.skipper_of(scope)?;
        let label = if scope.starts_with("fleet:") {
            "Stop fleet Skipper…"
        } else {
            "Stop project Skipper…"
        };
        Some(Item {
            danger: true,
            ..item(
                "indicators-square-stop",
                label,
                None,
                Act::SkipperStopAsk(scope.to_owned()),
            )
        })
    }

    /// Shows the Skipper of a project name or `fleet:<name>`, or starts it.
    /// A fleet Skipper takes over the project Skippers of its fleet: the
    /// person sees which ones, with their open work, and confirms first.
    /// With nothing to take over, it asks nothing. A preview that fails
    /// starts nothing.
    pub fn start_skipper(&mut self, scope: &str, cx: &mut Context<Self>) {
        if let Some(i) = self.skipper_of(scope) {
            let id = self.screens[i].info.id.clone();
            self.show_session(&id);
            self.keys = Keys::Tree;
            return;
        }
        if self.local_only("Skippers") || self.skipper_wanted.as_deref() == Some(scope) {
            return;
        }
        let Some(fleet) = scope.strip_prefix("fleet:").map(str::to_owned) else {
            return self.run_skipper(scope, Vec::new(), cx);
        };
        if skiff_client::skipper::too_old_for_fleet(&self.connection.version) {
            self.error = Some(format!(
                "skiffd {} cannot start a fleet Skipper. Update Skiff first",
                self.connection.version
            ));
            return;
        }
        let (scope, name) = (scope.to_owned(), fleet.clone());
        self.bg_client(
            cx,
            move |client| async move {
                skiff_client::fleet::preview(&client, &fleet, None)
                    .await
                    .map_err(|e| format!("{e:#}"))
            },
            move |this, preview: Result<Vec<skiff_client::fleet::Taken>, String>, cx| match preview
            {
                Err(e) => this.error = Some(e),
                Ok(taken) if taken.is_empty() => this.run_skipper(&scope, taken, cx),
                Ok(taken) => {
                    this.confirm = Some(Confirm {
                        title: format!("Start the {name} Skipper?"),
                        body: skiff_client::fleet::summary(&taken),
                        action: "Start fleet Skipper".into(),
                        act: Act::SkipperRun(scope, taken),
                    });
                }
            },
        );
    }

    /// Start on this Host. The confirmation covers only the previewed Skippers.
    fn run_skipper(
        &mut self,
        scope: &str,
        confirmed: Vec<skiff_client::fleet::Taken>,
        cx: &mut Context<Self>,
    ) {
        if let Some(i) = self.skipper_of(scope) {
            let id = self.screens[i].info.id.clone();
            self.show_session(&id);
            return;
        }
        // The `skiff` command here starts it on this computer's skiffd.
        if self.local_only("The Skippers") {
            return;
        }
        let Some(cli) = std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.join("skiff")))
            .filter(|p| p.is_file())
        else {
            self.error = Some("The skiff command is not beside this program".into());
            return;
        };
        self.skipper_wanted = Some(scope.to_owned());
        let scope = scope.to_owned();
        let generation = self.hosts.generation;
        let wanted = scope.clone();
        let live = self.live();
        let rt = self.rt.clone();
        let client = self.connection.client.clone();
        self.bg(
            cx,
            move || {
                let socket = skiff_core::state::socket();
                if live {
                    return rt.block_on(open_live_skipper(&client, &scope, &confirmed, &cli));
                }
                match scope.strip_prefix("fleet:") {
                    Some(fleet) => skiff_client::skipper::start_fleet(&socket, &cli, fleet),
                    None => skiff_client::skipper::start_project(&socket, &cli, &scope),
                }
            },
            move |this, started, _| {
                if this.hosts.generation != generation {
                    return;
                }
                if let Err(e) = &started {
                    this.error = Some(format!("{e:#}"));
                }
                if this.skipper_wanted.as_deref() == Some(&wanted) {
                    match started {
                        Ok(id) if this.find(&id).is_some() => {
                            this.skipper_wanted = None;
                            this.show_session(&id);
                        }
                        Err(_) => this.skipper_wanted = None,
                        _ => {}
                    }
                }
            },
        );
    }

    /// Add to fleet… and Move to fleet…: the project goes to `fleet`. When
    /// the fleet's Skipper runs and the project has one, the fleet Skipper
    /// takes it over: one confirm names it first. A cancel or a failed
    /// preview changes nothing.
    pub fn join_fleet(&mut self, project: String, fleet: String, cx: &mut Context<Self>) {
        if self.local_only("Fleets") {
            return;
        }
        self.pending_drop = None;
        let takes = !fleet.is_empty()
            && self.skipper_of(&format!("fleet:{fleet}")).is_some()
            && self.skipper_of(&project).is_some();
        // A fleet the open workspace does not name, or none, would take the project out of view.
        self.keep_in_view(&project, (!fleet.is_empty()).then_some(fleet.as_str()));
        if !takes {
            return self.project_edit(cx, move || {
                skiff_core::config::set_project_fleet(&project, &fleet)
            });
        }
        let (to, join) = (fleet.clone(), project.clone());
        self.bg_client(
            cx,
            move |client| async move {
                skiff_client::fleet::preview(&client, &to, Some(&join))
                    .await
                    .map_err(|e| format!("{e:#}"))
            },
            move |this, preview: Result<Vec<skiff_client::fleet::Taken>, String>, cx| match preview
            {
                Err(e) => this.error = Some(e),
                Ok(taken) if taken.is_empty() => this.project_edit(cx, move || {
                    skiff_core::config::set_project_fleet(&project, &fleet)
                }),
                Ok(taken) => {
                    this.confirm = Some(Confirm {
                        title: format!("Add {project} to {fleet}?"),
                        body: skiff_client::fleet::summary(&taken),
                        action: "Add to fleet".into(),
                        act: Act::JoinFleet(project, fleet, taken),
                    });
                }
            },
        );
    }

    /// The takeover the person confirmed: the fleet Skipper takes the
    /// project's Skipper over, and the project joins the fleet.
    fn take_over(
        &mut self,
        project: String,
        fleet: String,
        confirmed: Vec<skiff_client::fleet::Taken>,
        cx: &mut Context<Self>,
    ) {
        if self.local_only("Fleets") {
            return;
        }
        let scope = format!("fleet:{fleet}");
        self.bg_client(
            cx,
            move |client| async move {
                let socket = skiff_core::state::socket();
                let current = skiff_client::fleet::preview(&client, &fleet, Some(&project))
                    .await
                    .map_err(|e| format!("{e:#}"))?;
                if current != confirmed {
                    return Err("The fleet changed. Open the menu again.".to_owned());
                }
                skiff_client::fleet::takeover(&client, &socket, &fleet, Some(&project), true)
                    .await
                    .map(|_| ())
                    .map_err(|e| format!("{e:#}"))
            },
            move |this, done: Result<(), String>, cx| {
                // A drop that waited for this takeover lands after it. A failure drops it.
                let waiting = this.pending_drop.take();
                match done {
                    Err(e) => this.error = Some(e),
                    Ok(()) => {
                        if let Some((moving, drop)) = waiting {
                            this.place_drop(moving, drop, cx);
                        }
                        if let Some(i) = this.skipper_of(&scope) {
                            let id = this.screens[i].info.id.clone();
                            this.show_session(&id);
                        }
                    }
                }
                this.send(crate::daemon::Command::Projects);
            },
        );
    }

    /// Rename fleet…: the fleet's ledger rows, its Skipper's folder, mark
    /// and name, and its projects take the new name in one move. A refusal
    /// stays in the dialog.
    pub fn rename_fleet(&mut self, old: String, new: String, cx: &mut Context<Self>) {
        if self.local_only("Fleets") {
            return;
        }
        let (from, to) = (old.clone(), new.trim().to_owned());
        let name = to.clone();
        self.bg_client(
            cx,
            move |client| async move {
                skiff_client::fleet::rename(&client, &from, &to)
                    .await
                    .map_err(|e| format!("{e:#}"))
            },
            move |this, done: Result<(), String>, _| match done {
                Err(e) => match &mut this.prompt {
                    Some(p) => {
                        p.busy = false;
                        p.error = Some(e);
                    }
                    // From the field under a new fleet's head: no dialog holds the refusal.
                    None => this.error = Some(e),
                },
                Ok(()) => {
                    this.close_prompt();
                    // A renamed fleet keeps its choices.
                    if this.fleet_hidden(&old) {
                        this.set_fleet_hidden(&old, false);
                        this.set_fleet_hidden(&name, true);
                    }
                    if this.folds.remove(&section_key(Some(&old))) {
                        this.folds.insert(section_key(Some(&name)));
                    }
                    this.rename_workspace_fleet(&old, &name);
                    this.send(crate::daemon::Command::Projects);
                }
            },
        );
    }

    pub(crate) fn skipper_end_body(&self, s: &SessionInfo) -> String {
        let scope = s.skipper.as_deref().unwrap_or("grand");
        let count = self
            .mission_rows()
            .iter()
            .filter(|r| {
                r.kind != "plan"
                    && r.owner == scope
                    && r.state != "done"
                    && r.closed_at.is_none()
                    && r.bucket != Some("finished")
            })
            .count();
        format!(
            "Stops {} and removes its session. Its panes keep running and its Ledger rows stay. Open tasks: {count}.",
            Self::agent_name(s)
        )
    }

    pub(crate) fn watch_items(&self, i: usize) -> Vec<Entry> {
        let s = &self.screens[i].info;
        let restart = s.watch.as_ref().is_some_and(|w| w.failure.is_some());
        if self.remote() || !(restart || s.coordinator && s.watch.is_none()) {
            return vec![];
        }
        let mut entries = Vec::new();
        if !self.live() {
            entries.push(Entry::Item(item(
                "schedule-refresh-cw",
                if restart {
                    "Restart watcher"
                } else {
                    "Start watcher"
                },
                None,
                Act::Watch(s.id.clone(), restart),
            )));
        }
        if s.coordinator {
            entries.push(Entry::Item(item(
                "documents-folder-open",
                "Open watcher log",
                None,
                Act::WatchLog,
            )));
        }
        entries
    }

    fn watch_session(&mut self, id: String, restart: bool, cx: &mut Context<Self>) {
        if self.live() || self.local_only("Watchers") {
            return;
        }
        let Some(i) = self.find(&id) else {
            self.error = Some("Session closed".into());
            return;
        };
        let s = &self.screens[i].info;
        if restart && !s.watch.as_ref().is_some_and(|w| w.failure.is_some()) {
            self.error = Some("Watcher no longer reports a failure".into());
            return;
        }
        self.bg(
            cx,
            move || -> anyhow::Result<bool> {
                let cli = std::env::current_exe()?.with_file_name("skiff");
                anyhow::ensure!(
                    cli.is_file(),
                    "The skiff command is not beside this program"
                );
                let socket = skiff_core::state::socket();
                if restart {
                    skipper::restart_watch(&socket, &cli, &id, false)
                } else {
                    skipper::start_watch(&socket, &cli, &id, false)
                }
            },
            |this, result, _| match result {
                Err(e) => this.error = Some(format!("{e:#}")),
                Ok(false) => this.error = Some("A watcher already runs".into()),
                Ok(true) => {}
            },
        );
    }

    fn avatar_menu(&mut self, scope: String, first: u32, at: Point<Pixels>) {
        let (seed, color) = self.avatars.get(&scope).cloned().unwrap_or_default();
        let choice = |label: String, seed, color| {
            Entry::Item(Item {
                icon: None,
                ..item("", &label, None, Act::AvatarSet(scope.clone(), seed, color))
            })
        };
        let mut entries = vec![Entry::Item(item(
            "schedule-refresh-cw",
            "Shuffle",
            None,
            Act::AvatarChoices(scope.clone(), first.wrapping_add(12)),
        ))];
        for n in 0..12 {
            entries.push(choice(
                format!("Face {}", n + 1),
                first.wrapping_add(n),
                color.clone(),
            ));
        }
        entries.push(Entry::Head("COLOR".into()));
        entries.push(Entry::Item(item(
            "tools-sparkles",
            "Custom color…",
            None,
            Act::AvatarCustom(scope.clone(), seed),
        )));
        entries.push(choice("Reset color".into(), seed, None));
        for c in crate::face::AVATAR_SWATCHES {
            entries.push(choice(c.into(), seed, Some(c.into())));
        }
        self.open_ctx(
            format!("Avatar: {scope}"),
            entries,
            at,
            self.project_color(None),
        );
    }

    /// What stands in an item's icon column instead of an icon: an avatar
    /// to pick, or the badge of a project to add.
    pub(crate) fn menu_lead(&self, act: &Act) -> Option<AnyElement> {
        use crate::face::motion;
        if let Act::AddKnown(path) = act {
            let p = self.inventory.iter().find(|p| &p.path == path)?;
            let pc = self.project_color(Some(p));
            return Some(
                div()
                    .size(px(20.))
                    .flex_none()
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family("JetBrains Mono")
                    .text_size(px(10.))
                    .text_color(rgb(pc))
                    .bg(rgba_of(pc, 0.1))
                    .child(p.short.clone())
                    .into_any_element(),
            );
        }
        let Act::AvatarSet(scope, seed, color) = act else {
            return None;
        };
        let mut spec = self.face_spec(Some(scope), 20., motion::Life::Asleep);
        spec.seed = Some(*seed);
        spec.color =
            crate::face::avatar_color(scope, color.as_deref(), Some(self.face_theme(Some(scope))));
        Some(
            div()
                .relative()
                .size(px(20.))
                .flex_none()
                .child(motion::picture(spec, 20.))
                .into_any_element(),
        )
    }

    fn save_avatar(
        &mut self,
        scope: String,
        seed: u32,
        color: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.local_only("Skipper avatars") {
            return;
        }
        self.project_edit(cx, move || {
            let cfg = skiff_core::config::load()?;
            let dir = match scope.strip_prefix("fleet:") {
                Some(fleet) => skipper::fleet_folder(&cfg, fleet)?,
                None => skipper::project_folder(&cfg, &scope)?,
            };
            std::fs::create_dir_all(&dir)?;
            let mut doc = toml_edit::DocumentMut::new();
            doc["avatar"] = toml_edit::value(format!("gen:{seed}"));
            if let Some(c) = color {
                doc["color"] = toml_edit::value(c);
            }
            std::fs::write(dir.join(skipper::AVATAR_FILE), doc.to_string())?;
            Ok(())
        });
    }

    pub(crate) fn ask_stop_skipper(&mut self, scope: &str) {
        let Some(i) = self.skipper_of(scope) else {
            return;
        };
        let s = &self.screens[i].info;
        let fleet = scope.strip_prefix("fleet:");
        self.confirm = Some(Confirm {
            title: format!("Stop the {} Skipper?", fleet.unwrap_or(scope)),
            body: self.skipper_end_body(s),
            action: if fleet.is_some() {
                "Stop fleet Skipper".into()
            } else {
                "Stop project Skipper".into()
            },
            act: Act::End(s.id.clone()),
        });
    }

    // ---- The fleet menu ----

    /// A right-click on a fleet's head, and its ⋯.
    pub fn fleet_menu(&mut self, fleet: &str, at: Point<Pixels>) {
        let scope = format!("fleet:{fleet}");
        let runs = self.skipper_of(&scope).is_some();
        let mut entries = vec![Entry::Item(item(
            "tools-sparkles",
            if runs {
                "Open fleet Skipper"
            } else {
                "Start fleet Skipper"
            },
            None,
            self.skipper_action(scope.clone()),
        ))];
        entries.extend(self.skipper_stop_item(&scope).map(Entry::Item));
        entries.push(Entry::Sep);
        // The label says what a click does.
        let hidden = self.fleet_hidden(fleet);
        entries.push(Entry::Item(item(
            if hidden { "eye" } else { "eye-off" },
            if hidden {
                "Show projects"
            } else {
                "Hide projects"
            },
            None,
            Act::FleetHide(fleet.to_owned(), !hidden),
        )));
        entries.push(Entry::Sep);
        entries.push(Entry::Item(item(
            "tools-pencil",
            "Rename fleet…",
            None,
            Act::FleetRenameAsk(fleet.to_owned()),
        )));
        entries.push(Entry::Item(item(
            "code-ungroup",
            if runs {
                "Remove fleet…"
            } else {
                "Remove fleet"
            },
            None,
            Act::FleetRemoveAsk(fleet.to_owned()),
        )));
        if self.remote() {
            for entry in &mut entries {
                if let Entry::Item(i) = entry {
                    i.disabled =
                        !matches!(i.act, Act::FleetHide(..)) && !matches!(i.act, Act::Show(_));
                }
            }
        } else {
            entries.extend(self.fleet_workspace_item(fleet).map(Entry::Item));
        }
        self.open_ctx(
            format!("Fleet {fleet}"),
            entries,
            at,
            self.project_color(None),
        );
    }

    /// Add to fleet… and Move to fleet…: pick the fleet the project sits in.
    fn ask_fleet(&mut self, project: &str) {
        let Some(p) = self.projects.iter().find(|p| p.name == project) else {
            return;
        };
        let now = p.fleet.clone();
        self.open_prompt(Prompt {
            title: format!("Fleet for {project}"),
            body: "Projects with the same fleet go under one fleet head in the side panel. Pick a fleet or type a new name.".into(),
            placeholder: "a fleet name".into(),
            action: "Set fleet".into(),
            value: now.clone().unwrap_or_default(),
            allow_empty: true,
            options: self.fleet_names(),
            clear: now.map(|_| "No fleet: back under Projects".to_owned()),
            ask: Ask::Fleet(project.to_owned()),
            ..Default::default()
        });
    }

    fn ask_rename_fleet(&mut self, fleet: &str) {
        let n = self.fleet_members(fleet).len();
        self.open_prompt(Prompt {
            title: format!("Rename fleet {fleet}"),
            body: if n == 1 {
                "The 1 project in it keeps the new name.".into()
            } else {
                format!("The {n} projects in it keep the new name.")
            },
            placeholder: "a fleet name".into(),
            action: "Rename".into(),
            value: fleet.to_owned(),
            ask: Ask::RenameFleet(fleet.to_owned()),
            ..Default::default()
        });
    }

    /// Remove fleet: every project of `fleet` goes back under Projects.
    fn dissolve_fleet(&mut self, fleet: &str, cx: &mut Context<Self>) {
        let members = self.fleet_members(fleet);
        for project in &members {
            self.keep_in_view(project, None);
        }
        self.set_fleet_hidden(fleet, false);
        self.folds.remove(&section_key(Some(fleet)));
        self.project_edit(cx, move || {
            for project in &members {
                skiff_core::config::set_project_fleet(project, "")?;
            }
            Ok(())
        });
    }

    /// Runs a fleet or Skipper action. An action of another kind comes back.
    pub fn fleet_act(
        &mut self,
        act: Act,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> Option<Act> {
        match act {
            Act::Avatar(scope) => {
                let seed = self.avatars.get(&scope).map_or(0, |a| a.0);
                self.avatar_menu(scope, seed, at);
            }
            Act::AvatarCustom(scope, seed) => {
                let apply = Entry::Item(Item {
                    icon: None,
                    disabled: true,
                    ..item("", "Set color #", None, Act::AvatarSet(scope, seed, None))
                });
                self.open_ctx(
                    "Custom color #rrggbb".into(),
                    vec![apply],
                    at,
                    self.project_color(None),
                );
                if let Some(menu) = &mut self.ctx {
                    menu.filter = true;
                }
            }
            Act::AvatarChoices(scope, first) => self.avatar_menu(scope, first, at),
            Act::AvatarSet(scope, seed, color) => self.save_avatar(scope, seed, color, cx),
            Act::Watch(id, restart) => self.watch_session(id, restart, cx),
            Act::LedgerToggle => self.toggle_ledger(),
            Act::AdmiralFolder if !self.remote() => {
                match skiff_core::config::load().and_then(|cfg| skipper::folder(&cfg)) {
                    Ok(dir) if dir.is_dir() => self.reveal_path(dir, false, cx),
                    Ok(_) => self.error = Some("Skiff agent folder unavailable".into()),
                    Err(e) => self.error = Some(e.to_string()),
                }
            }
            Act::WatchLog if !self.remote() => {
                let path = skiff_core::state::socket().with_extension("watch.log");
                if !path.is_file() {
                    self.error = Some("Watcher log unavailable".into());
                } else if let Err(e) = skiff_core::open::open_default(&path) {
                    self.error = Some(e.to_string());
                }
            }
            Act::FleetMenu(fleet) => self.fleet_menu(&fleet, at),
            Act::SetFleetAsk(project) => self.ask_fleet(&project),
            Act::FleetHide(fleet, hide) => self.set_fleet_hidden(&fleet, hide),
            Act::FleetRenameAsk(fleet) => self.ask_rename_fleet(&fleet),
            Act::FleetRemoveAsk(fleet) => {
                // The fleet is gone, so its Skipper stops: one confirm.
                let Some(i) = self.skipper_of(&format!("fleet:{fleet}")) else {
                    return self.fleet_act(Act::FleetRemove(fleet, None), at, cx);
                };
                let id = self.screens[i].info.id.clone();
                self.confirm = Some(Confirm {
                    title: format!("Remove fleet {fleet}?"),
                    body: format!(
                        "{}. The {fleet} Skipper stops.",
                        self.fleet_members(&fleet).join(", ")
                    ),
                    action: "Remove fleet".into(),
                    act: Act::FleetRemove(fleet, Some(id)),
                });
            }
            Act::FleetRemove(fleet, confirmed) => {
                if self.local_only("Fleets") {
                    return None;
                }
                let current = self
                    .skipper_of(&format!("fleet:{fleet}"))
                    .map(|i| self.screens[i].info.id.clone());
                if current != confirmed {
                    self.error = Some("Fleet Skipper changed. Open the menu again.".into());
                } else if let Some(id) = confirmed {
                    self.bg_client(
                        cx,
                        move |client| async move { client.kill(&id).await },
                        move |this, stopped, cx| match stopped {
                            Ok(()) if !this.remote() => this.dissolve_fleet(&fleet, cx),
                            Err(e) => this.error = Some(e.to_string()),
                            _ => {}
                        },
                    );
                } else {
                    self.dissolve_fleet(&fleet, cx);
                }
            }
            Act::SkipperStart(scope) => self.start_skipper(&scope, cx),
            Act::SkipperRun(scope, confirmed) => self.run_skipper(&scope, confirmed, cx),
            Act::JoinFleet(project, fleet, confirmed) => {
                self.take_over(project, fleet, confirmed, cx)
            }
            Act::SkipperStopAsk(scope) => self.ask_stop_skipper(&scope),
            Act::WorkspaceSet(fleet, reference, on) => self.set_included(fleet, &reference, on),
            Act::WorkspaceOpen(path) => self.open_workspace(&path),
            Act::WorkspaceChoose => self.choose_workspace(cx),
            Act::WorkspaceRecent => {
                let entries = self.workspace_entries();
                self.open_ctx(
                    "Open recent workspace".into(),
                    entries,
                    at,
                    self.project_color(None),
                );
            }
            Act::WorkspaceNew => self.edit_workspace(true),
            Act::WorkspaceEdit => self.edit_workspace(false),
            Act::WorkspaceClose => self.close_workspace(),
            Act::WorkspaceSaveAgain => self.save_again(),
            other => return Some(other),
        }
        None
    }
}

/// Use the existing connection. The CLI's Skipper launcher would also start
/// a watcher and could start a daemon after a disconnect.
async fn open_live_skipper(
    client: &skiff_client::Client,
    scope: &str,
    confirmed: &[skiff_client::fleet::Taken],
    cli: &std::path::Path,
) -> anyhow::Result<String> {
    use anyhow::{bail, ensure};
    use skiff_client::{fleet, skipper};
    use skiff_core::session::SessionState;

    let (opened, target, taken) = if let Some(name) = scope.strip_prefix("fleet:") {
        let preview = fleet::preview(client, name, None).await?;
        ensure!(
            preview == confirmed,
            "The fleet changed. Start the Skipper again."
        );
        let opened = skipper::open_fleet(client, name).await?;
        let mut note = String::new();
        if !preview.is_empty() {
            let socket = skiff_core::state::socket();
            let current = fleet::preview(client, name, None).await?;
            ensure!(
                current == confirmed,
                "The fleet changed. Check its Skippers."
            );
            let rows = fleet::takeover(client, &socket, name, None, !opened.created).await?;
            note = format!(" {}", fleet::line(name, &rows));
        }
        (opened, skipper::Scope::Fleet(name.to_owned()), note)
    } else {
        (
            skipper::open_project(client, scope).await?,
            skipper::Scope::Project(scope.to_owned()),
            String::new(),
        )
    };
    let id = opened.session.id;
    if opened.created {
        let greeting = skipper::first_message(&skiff_core::config::load()?, &target)? + &taken;
        // The normal send command checks the foreground program, draft and
        // approval state again. Never force a send or retry a refusal.
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            let Some(session) = client
                .list_sessions()
                .await?
                .into_iter()
                .find(|s| s.id == id)
            else {
                bail!("The Skipper closed")
            };
            ensure!(
                !session.draft
                    && session.last_person_input_at.is_none()
                    && !matches!(session.state, SessionState::Waiting | SessionState::Done),
                "The Skipper did not receive its first message"
            );
            if session.state == SessionState::Idle
                && !session.turn.open
                && session.foreground_program.is_some()
            {
                break;
            }
            ensure!(
                std::time::Instant::now() < until,
                "The Skipper was not ready for its first message"
            );
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
        let out = std::process::Command::new(cli)
            .env_remove("SKIFF_SESSION")
            .args(["send", &id, &greeting, "--enter"])
            .stdin(std::process::Stdio::null())
            .output()?;
        ensure!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(id)
}
