//! Drag a project's row or a fleet's head in the tree. Over a project, the
//! top and bottom quarters drop the drag next to it; the middle half makes a
//! fleet with a lone project, or joins the project's fleet. A fleet head
//! takes a project at the top of its fleet. The Projects head takes it out
//! of its fleet. A fleet moves whole, before or after another fleet.
//! `workspace/treeDrag.ts` and `fleets.ts` of the desktop app.
use crate::i18n;
use gpui::{Context, IntoElement, ParentElement, Render, Styled, Window, div, px, rgb};

use crate::{
    Workspace,
    ui::{Act, Confirm},
};

/// What is in the air: one project, or a fleet with its projects.
#[derive(Clone)]
pub struct TreeDrag {
    pub projects: Vec<String>,
    /// A fleet moves whole and keeps its name.
    pub fleet: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Mark {
    Before,
    After,
    Into,
}

/// What a drop does: where the moved projects land, and the fleet they end in.
#[derive(Clone, PartialEq)]
pub struct TreeDrop {
    /// The project the moved ones land next to.
    pub anchor: String,
    pub after: bool,
    /// The moved projects' fleet after the drop. `None`: a fleet moves whole.
    pub fleet: Option<Option<String>>,
    /// A drop on a lone project: it goes into the new fleet too.
    pub make: Option<String>,
    /// The row that shows the drop, and how.
    pub key: String,
    pub mark: Mark,
    pub label: String,
}

/// The name at the pointer while a row is in the air.
pub struct Ghost {
    pub name: String,
    /// What a drop here does. The rows set it while the pointer moves.
    pub label: std::rc::Rc<std::cell::RefCell<String>>,
    pub ink: u32,
    pub ground: u32,
}

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let chip = |words: String| {
            div()
                .px(px(8.))
                .py(px(3.))
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(self.ink))
                .bg(rgb(self.ground))
                .child(words)
        };
        let label = self.label.borrow().clone();
        div()
            .flex()
            .gap(px(6.))
            .text_color(rgb(self.ink))
            .text_size(px(12.))
            .font_family("Inter")
            .child(chip(self.name.clone()))
            .children((!label.is_empty()).then(|| chip(label)))
    }
}

impl Workspace {
    fn fleet_of(&self, name: &str) -> Vec<&str> {
        self.projects
            .iter()
            .filter(|p| p.fleet.as_deref() == Some(name))
            .map(|p| p.name.as_str())
            .collect()
    }

    /// Every project in saved order, each fleet's projects together where its first one is.
    fn project_order(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for p in &self.projects {
            if out.contains(&p.name) {
                continue;
            }
            match &p.fleet {
                None => out.push(p.name.clone()),
                Some(f) => out.extend(self.fleet_of(f).into_iter().map(str::to_owned)),
            }
        }
        out
    }

    /// The words at the drop for a project that changes fleet.
    fn into_label(&self, moving: &str, fleet: Option<&str>) -> String {
        let from = self
            .projects
            .iter()
            .find(|p| p.name == moving)
            .and_then(|p| p.fleet.clone());
        match (fleet, from) {
            (Some(name), _) => i18n::arg("fleet.dropAdd", "name", &name),
            (None, Some(from)) => i18n::arg("fleet.dropOut", "name", &from),
            (None, None) => String::new(),
        }
    }

    /// The drop over the project row `target`, `at` 0..1 down the row.
    pub fn drop_on_project(&self, drag: &TreeDrag, target: &str, at: f32) -> Option<TreeDrop> {
        let q = self.projects.iter().find(|p| p.name == target)?;
        let key = format!("project:{target}");
        if let Some(fleet) = &drag.fleet {
            // A fleet lands before or after another fleet, whole.
            let name = q.fleet.as_deref()?;
            if name == fleet {
                return None;
            }
            let other = self.fleet_of(name);
            let before = at < 0.5;
            return Some(TreeDrop {
                anchor: if before {
                    other.first()?
                } else {
                    other.last()?
                }
                .to_string(),
                after: !before,
                fleet: None,
                make: None,
                key,
                mark: if before { Mark::Before } else { Mark::After },
                label: String::new(),
            });
        }
        let moving = drag.projects.first()?;
        let p = self.projects.iter().find(|p| p.name == *moving)?;
        if p.name == q.name {
            return None;
        }
        let q_fleet = q.fleet.clone();
        if (0.25..=0.75).contains(&at) {
            if q_fleet.is_some() && q_fleet == p.fleet {
                return None;
            }
            return Some(match &q_fleet {
                Some(f) => TreeDrop {
                    anchor: q.name.clone(),
                    after: true,
                    fleet: Some(Some(f.clone())),
                    make: None,
                    key,
                    mark: Mark::Into,
                    label: self.into_label(moving, Some(f)),
                },
                None => TreeDrop {
                    anchor: q.name.clone(),
                    after: true,
                    fleet: Some(None),
                    make: Some(q.name.clone()),
                    key,
                    mark: Mark::Into,
                    label: i18n::tr("fleet.dropMake").into(),
                },
            });
        }
        let before = at < 0.25;
        Some(TreeDrop {
            anchor: q.name.clone(),
            after: !before,
            label: if q_fleet != p.fleet {
                self.into_label(moving, q_fleet.as_deref())
            } else {
                String::new()
            },
            fleet: Some(q_fleet),
            make: None,
            key,
            mark: if before { Mark::Before } else { Mark::After },
        })
    }

    /// The drop over a section head: a fleet's, or Projects (`None`).
    pub fn drop_on_head(&self, drag: &TreeDrag, head: Option<&str>, at: f32) -> Option<TreeDrop> {
        let key = crate::fleet::section_key(head);
        if let Some(fleet) = &drag.fleet {
            let name = head.filter(|n| *n != fleet)?;
            let other = self.fleet_of(name);
            let before = at < 0.5;
            return Some(TreeDrop {
                anchor: if before {
                    other.first()?
                } else {
                    other.last()?
                }
                .to_string(),
                after: !before,
                fleet: None,
                make: None,
                key,
                mark: if before { Mark::Before } else { Mark::After },
                label: String::new(),
            });
        }
        let moving = drag.projects.first()?;
        let p = self.projects.iter().find(|p| p.name == *moving)?;
        match head {
            Some(name) => {
                // The top of the fleet.
                let first = self.fleet_of(name).first().map(|s| s.to_string())?;
                if first == *moving {
                    return None;
                }
                Some(TreeDrop {
                    anchor: first,
                    after: false,
                    fleet: Some(Some(name.to_owned())),
                    make: None,
                    key,
                    mark: Mark::Into,
                    label: if p.fleet.as_deref() == Some(name) {
                        String::new()
                    } else {
                        self.into_label(moving, Some(name))
                    },
                })
            }
            None => {
                // The top of the projects in no fleet.
                let first = self
                    .projects
                    .iter()
                    .find(|x| x.fleet.is_none())
                    .or(self.projects.first())?
                    .name
                    .clone();
                if first == *moving {
                    return None;
                }
                Some(TreeDrop {
                    anchor: first,
                    after: false,
                    fleet: Some(None),
                    make: None,
                    key,
                    mark: Mark::After,
                    label: self.into_label(moving, None),
                })
            }
        }
    }

    /// The release over a row: the drop the row showed. A project Skipper
    /// that comes under a running fleet Skipper is taken over first, after
    /// one confirm that names it. Cancel, or a preview that fails, changes
    /// nothing.
    pub fn release_drop(&mut self, drag: &TreeDrag, cx: &mut Context<Self>) {
        let Some(drop) = self.tree_drop.take() else {
            return;
        };
        if self.remote() {
            return;
        }
        self.pending_drop = None;
        let moving = drag.projects.clone();
        let join = match (&drop.fleet, &drop.make) {
            (Some(Some(fleet)), None) if self.skipper_of(&format!("fleet:{fleet}")).is_some() => {
                moving
                    .iter()
                    .find(|name| {
                        self.skipper_of(name).is_some()
                            && self
                                .projects
                                .iter()
                                .any(|p| p.name == **name && p.fleet.as_ref() != Some(fleet))
                    })
                    .map(|name| (name.clone(), fleet.clone()))
            }
            _ => None,
        };
        let Some((project, fleet)) = join else {
            return self.place_drop(moving, drop, cx);
        };
        self.pending_drop = Some((moving, drop));
        let (to, joins) = (fleet.clone(), project.clone());
        self.bg_client(
            cx,
            move |client| async move {
                skiff_client::fleet::preview(&client, &to, Some(&joins))
                    .await
                    .map_err(|e| format!("{e:#}"))
            },
            move |this, preview: Result<Vec<skiff_client::fleet::Taken>, String>, cx| match preview
            {
                Err(e) => {
                    this.pending_drop = None;
                    this.error = Some(e);
                }
                Ok(taken) if taken.is_empty() => {
                    if let Some((moving, drop)) = this.pending_drop.take() {
                        this.place_drop(moving, drop, cx);
                    }
                }
                Ok(taken) => {
                    this.confirm = Some(Confirm {
                        title: i18n::fill(i18n::tr("skiffAgent.joinTitle"), &[("project", &project.to_string()), ("fleet", &fleet.to_string())]),
                        body: skiff_client::fleet::summary(&taken),
                        action: i18n::tr("skiffAgent.joinAction").into(),
                        act: Act::JoinFleet(project, fleet, taken),
                    });
                }
            },
        );
    }

    /// The fleets and the project order after the drop, saved in one write.
    /// A fleet left with one project goes away, unless its Skipper runs.
    pub fn place_drop(&mut self, moving: Vec<String>, d: TreeDrop, cx: &mut Context<Self>) {
        let mut order: Vec<String> = self
            .project_order()
            .into_iter()
            .filter(|n| !moving.contains(n))
            .collect();
        let Some(at) = order.iter().position(|n| *n == d.anchor) else {
            return;
        };
        let at = at + usize::from(d.after);
        for (i, name) in moving.iter().enumerate() {
            order.insert(at + i, name.clone());
        }
        // The first "Fleet N" no fleet uses.
        let made = d.make.as_ref().map(|_| {
            let mut n = 1;
            while self
                .projects
                .iter()
                .any(|p| p.fleet.as_deref() == Some(format!("Fleet {n}").as_str()))
            {
                n += 1;
            }
            format!("Fleet {n}")
        });
        let was = |name: &str| {
            self.projects
                .iter()
                .find(|p| p.name == name)
                .and_then(|p| p.fleet.clone())
        };
        let mut next: Vec<(String, Option<String>)> =
            order.iter().map(|n| (n.clone(), was(n))).collect();
        for (name, fleet) in &mut next {
            if let Some(to) = &d.fleet
                && moving.contains(name)
            {
                *fleet = made.clone().or_else(|| to.clone());
            }
            if d.make.as_ref() == Some(name) {
                *fleet = made.clone();
            }
        }
        let size = |f: &str, next: &[(String, Option<String>)]| {
            next.iter().filter(|(_, x)| x.as_deref() == Some(f)).count()
        };
        let lone: Vec<String> = next
            .iter()
            .filter_map(|(_, f)| f.clone())
            .filter(|f| size(f, &next) == 1 && self.skipper_of(&format!("fleet:{f}")).is_none())
            .collect();
        for (_, fleet) in &mut next {
            if fleet.as_ref().is_some_and(|f| lone.contains(f)) {
                *fleet = None;
            }
        }
        let fleets: Vec<(String, String)> = next
            .iter()
            .filter(|(name, fleet)| was(name) != *fleet)
            .map(|(name, fleet)| (name.clone(), fleet.clone().unwrap_or_default()))
            .collect();
        // A project that leaves a fleet the workspace names stays in view.
        for (name, fleet) in &fleets {
            self.keep_in_view(name, (!fleet.is_empty()).then_some(fleet.as_str()));
        }
        let made = made.filter(|m| !lone.contains(m));
        self.project_edit(cx, move || {
            skiff_core::config::arrange_projects(&order, &fleets)
        });
        // A new fleet has its "Fleet N" name already: a field under its head
        // can give it another.
        if let Some(name) = made {
            self.input_open_selected(crate::fleet::NAME, &name);
            self.naming_fleet = Some((name, None));
        }
    }
}
