//! Fleets: the head of a fleet in the tree with its menu, the fleet a
//! project sits in, and the Skipper items of the project and fleet menus.
//! `workspace/sectionRows.ts`, `menus/fleet.ts` and `menus/skipper.ts` of
//! the desktop app.
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, SharedString, StatefulInteractiveElement, Styled,
    div, prelude::FluentBuilder, px, rgb, svg,
};
use skiff_core::session::SessionState;

use crate::{
    Keys, Menu, Workspace, icons,
    prompt::{Ask, Prompt},
    ui::{Act, Confirm, Entry, Item, item},
};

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
        let live = self.live();
        div()
            .id(SharedString::from(format!("head:{key}")))
            .group(group.clone())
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
                    div()
                        .id(SharedString::from(format!("hidden:{key}")))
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
            .when_some(menu_name.filter(|_| !live), |d, name| {
                let right = name.clone();
                d.child(button(format!("more:{key}"), "more").on_click(cx.listener(
                    move |this, e: &ClickEvent, _, cx| {
                        this.fleet_menu(&name, e.position());
                        cx.notify();
                    },
                )))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        this.fleet_menu(&right, e.position);
                        cx.notify();
                    }),
                )
            })
            .when(!live, |d| {
                d.child(button(format!("add:{key}"), "plus").on_click(cx.listener(
                    move |this, e: &ClickEvent, _, cx| {
                        // From a fleet's +: the project goes into the fleet.
                        this.add_to_fleet = add_name.clone();
                        this.open_menu(Menu::AddProject, e.position());
                        cx.notify();
                    },
                )))
            })
            .into_any_element()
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
            disabled: self.live() || !runs && p.error.is_some(),
            ..item("tools-sparkles", label, None, Act::SkipperStart(scope))
        })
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
            disabled: self.live(),
            ..item(
                "indicators-square-stop",
                label,
                None,
                Act::SkipperStopAsk(scope.to_owned()),
            )
        })
    }

    /// Shows the Skipper of a project name or `fleet:<name>`, or starts it as
    /// `skiff skipper` does. A fleet Skipper takes its project Skippers over.
    pub fn start_skipper(&mut self, scope: &str) {
        if let Some(i) = self.skipper_of(scope) {
            let id = self.screens[i].info.id.clone();
            self.show_session(&id);
            self.keys = Keys::Tree;
            return;
        }
        if self.live() || self.skipper_wanted.as_deref() == Some(scope) {
            return;
        }
        let Some(skiff) = std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.join("skiff")))
            .filter(|p| p.is_file())
        else {
            self.error = Some("The skiff command is not beside this program".into());
            return;
        };
        let args: Vec<String> = match scope.strip_prefix("fleet:") {
            Some(fleet) => vec![
                "skipper".into(),
                "--fleet".into(),
                fleet.into(),
                "--yes".into(),
            ],
            None => vec!["skipper".into(), "--project".into(), scope.into()],
        };
        self.skipper_wanted = Some(scope.to_owned());
        let errors = self.errors.clone();
        std::thread::spawn(move || {
            let out = std::process::Command::new(skiff)
                .args(args)
                .arg("--no-attach")
                .stdin(std::process::Stdio::null())
                .output();
            let failed = match out {
                Ok(o) if o.status.success() => return,
                Ok(o) => String::from_utf8_lossy(&o.stderr).trim().to_owned(),
                Err(e) => e.to_string(),
            };
            let _ = errors.try_send(failed);
        });
    }

    fn ask_stop_skipper(&mut self, scope: &str) {
        let Some(i) = self.skipper_of(scope) else {
            return;
        };
        let s = &self.screens[i].info;
        let fleet = scope.strip_prefix("fleet:");
        self.confirm = Some(Confirm {
            title: format!("Stop the {} Skipper?", fleet.unwrap_or(scope)),
            body: format!(
                "Stops {} and removes its session. The panes it started keep running, and its ledger rows stay.",
                Self::agent_name(s)
            ),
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
        if self.live() {
            return;
        }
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
            Act::SkipperStart(scope.clone()),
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

    /// Every project of `fleet` goes to the fleet `to`. Empty: back under Projects.
    pub fn move_fleet(&mut self, fleet: &str, to: String, cx: &mut Context<Self>) {
        let members = self.fleet_members(fleet);
        if self.fleet_hidden(fleet) {
            // A renamed fleet keeps its choice.
            self.set_fleet_hidden(fleet, false);
            if !to.is_empty() {
                self.set_fleet_hidden(&to, true);
            }
        }
        if self.folds.remove(&section_key(Some(fleet))) && !to.is_empty() {
            self.folds.insert(section_key(Some(&to)));
        }
        self.project_edit(cx, move || {
            for project in &members {
                skiff_core::config::set_project_fleet(project, &to)?;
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
            Act::FleetMenu(fleet) => self.fleet_menu(&fleet, at),
            Act::SetFleetAsk(project) => self.ask_fleet(&project),
            Act::FleetHide(fleet, hide) => self.set_fleet_hidden(&fleet, hide),
            Act::FleetRenameAsk(fleet) => self.ask_rename_fleet(&fleet),
            Act::FleetRemoveAsk(fleet) => {
                // The fleet is gone, so its Skipper stops: one confirm.
                if self.skipper_of(&format!("fleet:{fleet}")).is_none() {
                    return self.fleet_act(Act::FleetRemove(fleet), at, cx);
                }
                self.confirm = Some(Confirm {
                    title: format!("Remove fleet {fleet}?"),
                    body: format!(
                        "{}. The {fleet} Skipper stops.",
                        self.fleet_members(&fleet).join(", ")
                    ),
                    action: "Remove fleet".into(),
                    act: Act::FleetRemove(fleet),
                });
            }
            Act::FleetRemove(fleet) => {
                if let Some(i) = self.skipper_of(&format!("fleet:{fleet}")) {
                    let id = self.screens[i].info.id.clone();
                    self.send(crate::daemon::Command::Kill(vec![id]));
                }
                self.move_fleet(&fleet, String::new(), cx);
            }
            Act::SkipperStart(scope) => self.start_skipper(&scope),
            Act::SkipperStopAsk(scope) => self.ask_stop_skipper(&scope),
            other => return Some(other),
        }
        None
    }
}
