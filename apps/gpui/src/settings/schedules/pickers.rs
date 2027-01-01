//! The When and For parts of a schedule's page: a Kit ToggleGroup for the
//! kind, then only the fields of that kind. The panel and the sheet show the same parts.
use super::{
    Form, K_CRON, K_DAY, K_PROJECT_PICK, K_SKIPPER, K_TYPE_PICK, Target, choice, days_of, hhmm,
    kind::{self, KINDS, Kind, Unit},
    when_words,
};
use crate::{
    Workspace,
    i18n::{self, tn, tr},
    inputs::{Inline, Look, OptionRow, Pick as PickTrigger, RowMark},
    ledger::Stop,
    tree::rgba_of,
};
use gpui::{
    AnyElement, Context, FontWeight, Pixels, Point, Window,
    base::{Toggle, ToggleGroup},
    div,
    prelude::*,
    px, rgb,
};
use skiff_client::schedule::{
    When,
    cron::{Cron, WEEK},
};

/// One member of a group of which one is on.
pub(super) struct Pick {
    pub value: &'static str,
    pub label: String,
    pub on: bool,
    pub off: bool,
}

/// A day's two letters for the Days items: "Mo", "Tu". The accessible name
/// stays the whole day.
fn day_letters(day: usize) -> String {
    let mut c = i18n::weekday(day, false).chars();
    c.next()
        .map(|first| first.to_uppercase().chain(c.take(1)).collect())
        .unwrap_or_default()
}

/// The agent and the model of a task type: "claude · opus", or the agent alone.
fn agent_words(x: &skiff_core::tasks::TaskType) -> String {
    match &x.model {
        Some(m) => format!("{} · {m}", x.agent),
        None => x.agent.clone(),
    }
}

fn kind_label(kind: Kind) -> &'static str {
    match kind {
        Kind::Daily => tr("schedules.kind.daily"),
        Kind::Weekdays => tr("schedules.kind.weekdays"),
        Kind::Weekly => tr("schedules.kind.weekly"),
        Kind::Monthly => tr("schedules.kind.monthly"),
        Kind::Interval => tr("schedules.kind.interval"),
        Kind::Continuous => tr("schedules.kind.continuous"),
        Kind::Custom => tr("schedules.every.custom"),
    }
}

impl Workspace {
    /// A Kit ToggleGroup that holds one choice: a press on a member picks
    /// `key` with the member's value. The group is one stop, and Kit moves
    /// the focus between its members.
    pub(super) fn schedule_toggles(
        &self,
        group: &'static str,
        label: &str,
        key: &'static str,
        picks: Vec<Pick>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let st = &self.ledger.editor;
        let draft = st.prompt_read;
        let route = self.hosts.generation;
        let making = st.making();
        let view = cx.entity();
        let stop = self.schedule_group(group, cx);
        let entry = picks
            .iter()
            .position(|p| p.on)
            .or_else(|| picks.iter().position(|p| !p.off))
            .unwrap_or(0);
        let members = picks.into_iter().enumerate().map(|(i, p)| {
            let id = format!("{group}-{}", p.value);
            let handle = self.schedule_member(&id, i == entry, stop, cx);
            let view = view.clone();
            let value = p.value;
            let toggle = Toggle::new(id)
                .track_focus(&handle)
                .pressed(p.on)
                .disabled(making || p.off)
                .accessibility_label(p.label.clone())
                .on_change(move |_, _, _, cx| {
                    view.update(cx, |this, cx| {
                        if this.hosts.generation == route && this.ledger.editor.prompt_read == draft
                        {
                            this.pick_schedules(key, value, cx);
                        }
                    });
                })
                .child(p.label);
            self.schedule_member_style(toggle, p.on, stop.filter(|_| !p.off), cx)
                .when(p.off, |b| b.opacity(0.5))
        });
        ToggleGroup::new(group)
            .aria_label(label.to_owned())
            .relative()
            .flex_none()
            .max_w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .children(stop.and_then(|_| self.sheet_marker()))
            .children(members)
            .into_any_element()
    }

    /// The day chips of a week: a Kit ToggleGroup in which each day is on or off.
    fn schedule_days(&self, mask: u8, cx: &Context<Self>) -> AnyElement {
        let st = &self.ledger.editor;
        let draft = st.prompt_read;
        let route = self.hosts.generation;
        let making = st.making();
        let view = cx.entity();
        let entry = WEEK
            .iter()
            .find(|&&(day, _, _)| mask & (1 << day) != 0)
            .unwrap_or(&WEEK[0])
            .0;
        let stop = self.schedule_group("sched-days-group", cx);
        let days = WEEK.iter().map(|&(day, _, _)| {
            let id = format!("sched-day-{day}");
            let handle = self.schedule_member(&id, day == entry, stop, cx);
            let selected = mask & (1 << day) != 0;
            let view = view.clone();
            let toggle = Toggle::new(id)
                .track_focus(&handle)
                .pressed(selected)
                .disabled(making)
                .accessibility_label(i18n::weekday(day as usize, true))
                .on_change(move |_, _, _, cx| {
                    view.update(cx, |this, cx| {
                        if this.hosts.generation == route && this.ledger.editor.prompt_read == draft
                        {
                            this.pick_schedules("set.schedules.days", &day.to_string(), cx);
                        }
                    });
                })
                .child(day_letters(day as usize));
            // Seven equal items across the row, with room between them.
            self.schedule_member_style(toggle, selected, stop, cx)
                .flex_1()
                .min_w(px(0.))
                .px(px(4.))
        });
        ToggleGroup::new("sched-days-group")
            .aria_label(tr("schedules.days"))
            .relative()
            .w_full()
            .min_w(px(0.))
            .flex()
            .items_center()
            .gap(px(6.))
            .children(stop.and_then(|_| self.sheet_marker()))
            .children(days)
            .into_any_element()
    }

    /// A Kit NumberInput with its step buttons, at the height of a control.
    fn schedule_number(
        &self,
        key: &'static str,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let making = self.ledger.editor.making();
        if !making {
            self.ledger.editor.stop(Stop::Field(key));
        }
        let focused = self.input_focused(key);
        let look = Look {
            mono: true,
            size: 13.,
            medium: false,
        };
        div()
            .relative()
            .flex_none()
            .w(px(92.))
            .h(px(28.))
            .flex()
            .items_center()
            .px(px(3.))
            .rounded(px(6.))
            .bg(rgba_of(t.text, 0.06))
            .when(focused, |d| {
                d.border_1().border_color(rgb(t.text_3)).px(px(2.))
            })
            .when(!making, |d| d.children(self.sheet_marker()))
            .child(self.input_el(key, look, t.text, "", window, cx))
            .into_any_element()
    }

    /// `.sf-row`: a label at the left, then its controls.
    pub(super) fn schedule_field_row(&self, label: &str, parts: Vec<AnyElement>) -> AnyElement {
        let t = self.tokens;
        div()
            .mt(px(8.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(13.))
            .text_color(rgb(t.text_2))
            .child(div().w(px(84.)).flex_none().child(label.to_owned()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .children(parts),
            )
            .into_any_element()
    }

    /// `.sf-stack`: a label on top, then its control at the full width of the
    /// page, for a value that needs the room: a picker's long name, the days.
    pub(super) fn schedule_stack_row(&self, label: &str, control: AnyElement) -> AnyElement {
        let t = self.tokens;
        div()
            .mt(px(8.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(4.))
            .text_size(px(13.))
            .text_color(rgb(t.text_2))
            .child(div().child(label.to_owned()))
            .child(div().w_full().min_w_0().flex().items_center().child(control))
            .into_any_element()
    }

    /// The When part: the kind in a Select, then only the fields of that kind.
    pub(super) fn sched_when_fields(
        &self,
        f: &Form,
        window: &Window,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let t = self.tokens;
        let st = &self.ledger.editor;
        let c24 = st.clock24;
        let w = f.when();
        // A goal with no run limit cannot run without a time.
        let continuous = f
            .goal()
            .is_none_or(|s| s.continuous || s.max_runs.is_some());
        let kinds = KINDS
            .iter()
            .map(|k| {
                let mut c = choice("set.schedules.every", k.id(), kind_label(*k), *k == f.kind);
                c.off = *k == Kind::Continuous && !continuous;
                c
            })
            .collect();
        let mut body = vec![self.schedule_pk(
            "kind",
            tr("schedules.when"),
            kind_label(f.kind).to_owned(),
            kinds,
            cx,
        )];
        if f.kind == Kind::Continuous {
            return body;
        }
        let time = |at| self.schedule_clock(at, c24, cx);
        match &w {
            When::Custom(_) => {
                if !f.making {
                    st.stop(Stop::Field(K_CRON));
                }
                let focused = self.input_focused(K_CRON);
                let look = Look {
                    mono: true,
                    size: 13.,
                    medium: false,
                };
                body.push(self.schedule_field_row(
                    tr("schedules.cron"),
                    vec![
                        div()
                            .flex_1()
                            .min_w(px(160.))
                            .h(px(28.))
                            .flex()
                            .items_center()
                            .px(px(10.))
                            .rounded(px(6.))
                            .bg(rgba_of(t.text, 0.06))
                            .when(focused, |d| {
                                d.border_1().border_color(rgb(t.text_3)).px(px(9.))
                            })
                            .relative()
                            .when(!f.making, |d| d.children(self.sheet_marker()))
                            .child(self.input_el(K_CRON, look, t.text, "", window, cx))
                            .into_any_element(),
                    ],
                ));
                // A cron line has its words under it.
                if Cron::parse(&f.cron).is_ok() {
                    let words = when_words(&f.cron, &w.words(), c24);
                    if words != f.cron.trim() {
                        body.push(self.schedule_note(words));
                    }
                }
            }
            When::Day { at } | When::Weekday { at } | When::Week { at, .. } => {
                if f.kind == Kind::Weekly {
                    body.push(self.schedule_stack_row(
                        tr("schedules.days"),
                        self.schedule_days(days_of(&w), cx),
                    ));
                }
                body.push(self.schedule_field_row(tr("schedules.lead.at"), vec![time(*at)]));
            }
            When::Month { at, .. } => {
                body.push(self.schedule_field_row(
                    tr("schedules.lead.onDay"),
                    vec![self.schedule_number(K_DAY, window, cx)],
                ));
                body.push(self.schedule_field_row(tr("schedules.lead.at"), vec![time(*at)]));
            }
            When::Interval {
                minutes,
                window: hours,
                ..
            } => {
                let (n, unit) = kind::amount(*minutes);
                let unit_word = |u: Unit, n: i64| {
                    tn(
                        match u {
                            Unit::Minutes => "schedules.unit.minutes",
                            Unit::Hours => "schedules.unit.hours",
                        },
                        n as usize,
                        &[],
                    )
                };
                let amounts = unit
                    .values()
                    .iter()
                    .map(|v| choice("set.schedules.amount", v.to_string(), v.to_string(), *v == n))
                    .collect();
                let units = [(Unit::Minutes, 30), (Unit::Hours, 1)]
                    .into_iter()
                    .map(|(u, first)| {
                        let count = if u == unit { n } else { first };
                        choice("set.schedules.unit", u.id(), unit_word(u, count), u == unit)
                    })
                    .collect();
                body.push(self.schedule_field_row(
                    tr("schedules.everyWord"),
                    vec![
                        self.schedule_pk("amount", tr("schedules.everyWord"), n.to_string(), amounts, cx),
                        self.schedule_pk("unit", tr("schedules.unit"), unit_word(unit, n), units, cx),
                    ],
                ));
                body.push(self.schedule_field_row(
                    tr("schedules.window"),
                    self.schedule_hours(*hours, c24, cx),
                ));
                body.push(self.schedule_stack_row(
                    tr("schedules.days"),
                    self.schedule_days(days_of(&w), cx),
                ));
            }
        }
        body
    }

    /// The hours of the day an interval runs in: all day, or from an hour to an hour.
    fn schedule_hours(
        &self,
        hours: Option<(u8, u8)>,
        c24: bool,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let word = |text: &str| div().flex_none().child(text.to_owned()).into_any_element();
        let Some((a, z)) = hours else {
            let mut list = vec![choice(
                "set.schedules.window",
                "all",
                tr("schedules.allDay"),
                true,
            )];
            list.extend((0..24u8).map(|n| {
                choice(
                    "set.schedules.window",
                    n.to_string(),
                    i18n::arg("schedules.fromHour", "at", &hhmm((n, 0), c24)),
                    false,
                )
            }));
            return vec![self.schedule_pk(
                "window",
                tr("schedules.window"),
                tr("schedules.allDay").to_owned(),
                list,
                cx,
            )];
        };
        let mut from = vec![choice(
            "set.schedules.from",
            "all",
            tr("schedules.allDay"),
            false,
        )];
        from.extend((0..z).map(|n| {
            choice(
                "set.schedules.from",
                n.to_string(),
                hhmm((n, 0), c24),
                n == a,
            )
        }));
        let to = (a + 1..=24u8)
            .map(|n| choice("set.schedules.to", n.to_string(), hhmm((n, 0), c24), n == z))
            .collect();
        vec![
            word(tr("schedules.from")),
            self.schedule_pk("from", tr("schedules.from"), hhmm((a, 0), c24), from, cx),
            word(tr("schedules.to")),
            self.schedule_pk("to", tr("schedules.to"), hhmm((z, 0), c24), to, cx),
        ]
    }

    /// The For part: Skipper or New session, then the pickers of that kind.
    /// A command or an existing goal pins the project.
    /// `fresh`: the schedule can go to a new session.
    pub(super) fn sched_for_fields(
        &self,
        now: &Target,
        fixed: bool,
        fresh: bool,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let t = self.tokens;
        let is_type = matches!(now, Target::Type { .. });
        let kinds = vec![
            Pick {
                value: "skipper",
                label: tr("schedules.skipperScope").to_owned(),
                on: !is_type,
                off: false,
            },
            Pick {
                value: "type",
                label: tr("schedules.newSession").to_owned(),
                on: is_type,
                off: !fresh && !is_type,
            },
        ];
        let mut parts = vec![self.schedule_toggles(
            "sched-for",
            tr("schedules.for"),
            "set.schedules.kind",
            kinds,
            cx,
        )];
        match now {
            Target::Skipper(owner) => parts.push(self.schedule_stack_row(
                tr("schedules.skipperScope"),
                self.schedule_skipper_box(owner, cx),
            )),
            Target::Type { project, .. } => {
                let project_el = if fixed {
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(t.text))
                        .children(self.project_mark(project, 16.))
                        .child(project.clone())
                        .into_any_element()
                } else {
                    self.schedule_picker(K_PROJECT_PICK, cx)
                };
                parts.push(self.schedule_stack_row(tr("schedules.project"), project_el));
                parts.push(self.schedule_stack_row(
                    tr("schedules.taskType"),
                    self.schedule_picker(K_TYPE_PICK, cx),
                ));
            }
        }
        parts
    }

    /// The Project or Task type picker of the page, at the height of a field.
    fn schedule_picker(&self, field: &'static str, cx: &Context<Self>) -> AnyElement {
        let st = &self.ledger.editor;
        let making = st.making();
        let (project, kind) = match st.form.as_ref().and_then(|f| f.target.as_ref()) {
            Some(Target::Type { project, kind }) => (project.as_str(), kind.as_str()),
            _ => ("", ""),
        };
        let id = format!("sched-pick:{field}");
        let (stop, handle) = st.control(&id, cx);
        let mark = (!making).then(|| self.sheet_marker()).flatten();
        let (lead, value, hint, empty) = if field == K_PROJECT_PICK {
            if project.is_empty() {
                (None, tr("schedules.chooseProject").to_owned(), String::new(), true)
            } else {
                (self.project_mark(project, 16.), project.to_owned(), String::new(), false)
            }
        } else {
            let found = st.tasks.iter().flatten().find(|x| x.name == kind);
            match found {
                Some(x) => (
                    Some(self.agent_glyph(&x.agent, x.command.as_deref(), 14.)),
                    x.name.clone(),
                    agent_words(x),
                    false,
                ),
                None if kind.is_empty() => {
                    (None, tr("schedules.chooseType").to_owned(), String::new(), true)
                }
                None => (None, kind.to_owned(), String::new(), false),
            }
        };
        // The popup is as wide as the page's fields. The sheet's has no fixed width.
        let width = if self.mission.open {
            360.
        } else {
            (self.ledger_panel_width() - crate::ledger::RAIL - 32.).max(240.)
        };
        let pick = PickTrigger {
            lead,
            value,
            hint,
            empty,
            handle,
            mark,
            lit: self.stop_on(stop),
            width,
            front: st.in_sheet.get() == self.mission.open,
            disabled: making,
        };
        let label = if field == K_PROJECT_PICK {
            tr("schedules.project")
        } else {
            tr("schedules.taskType")
        };
        let search = if field == K_PROJECT_PICK {
            tr("gpui.searchProjects")
        } else {
            tr("gpui.searchTaskTypes")
        };
        div()
            .flex_1()
            .min_w(px(160.))
            .h(px(32.))
            .map(|d| self.schedule_pointer(d, stop, cx))
            .child(self.pick_box(field, label, search, pick, cx))
            .into_any_element()
    }

    /// The rows of the Project or Task type picker.
    pub(crate) fn schedule_pick_options(&self, field: &str) -> Vec<OptionRow> {
        let st = &self.ledger.editor;
        let (project, kind) = match st.form.as_ref().and_then(|f| f.target.as_ref()) {
            Some(Target::Type { project, kind }) => (project.clone(), kind.clone()),
            _ => Default::default(),
        };
        if field == K_TYPE_PICK {
            // Every task type that can start, in file order. It opens at the current one.
            return st
                .tasks
                .iter()
                .flatten()
                .filter(|x| x.error.is_none())
                .map(|x| OptionRow {
                    label: x.name.clone(),
                    value: x.name.clone(),
                    hint: agent_words(x),
                    selected: x.name == kind,
                    mark: Some(RowMark::Agent {
                        agent: x.agent.clone(),
                        command: x.command.clone(),
                    }),
                    ..Default::default()
                })
                .collect();
        }
        let open: Vec<&skiff_core::project::Project> =
            self.projects.iter().filter(|p| !p.closed).collect();
        let remote = self.remote();
        let row = |p: &skiff_core::project::Project, group: &str, search_only: bool| OptionRow {
            label: p.name.clone(),
            value: p.name.clone(),
            // A remote Host's folder shows as the Host gave it: the client's home does not apply.
            hint: if remote {
                p.path.display().to_string()
            } else {
                crate::view::short_path(&p.path)
            },
            selected: p.name == project,
            group: group.to_owned(),
            mark: Some(RowMark::Project(p.name.clone())),
            search_only,
            ..Default::default()
        };
        // Recent: the projects with the newest session starts first.
        let mut started: Vec<(u64, usize)> = Vec::new();
        for s in &self.screens {
            if let Some(place) = self.session_place(&s.info) {
                match started.iter_mut().find(|(_, i)| *i == place.project) {
                    Some(e) => e.0 = e.0.max(s.info.started_at),
                    None => started.push((s.info.started_at, place.project)),
                }
            }
        }
        started.sort_by(|a, b| b.0.cmp(&a.0));
        let mut rows = Vec::new();
        let mut shown: Vec<&str> = Vec::new();
        if let Some(p) = open.iter().find(|p| p.name == project) {
            rows.push(row(p, tr("gpui.current"), false));
            shown.push(&p.name);
        }
        for (_, i) in started {
            let Some(p) = self.projects.get(i).filter(|p| !p.closed) else {
                continue;
            };
            if shown.len() >= 6 || shown.contains(&p.name.as_str()) {
                continue;
            }
            rows.push(row(p, tr("schedules.group.recent"), false));
            shown.push(&p.name);
        }
        // The list has room for 8 rows. The other projects show for typed text.
        for p in &open {
            if shown.contains(&p.name.as_str()) {
                continue;
            }
            let room = shown.len() < 8;
            rows.push(row(p, tr("schedules.group.projects"), !room));
            if room {
                shown.push(&p.name);
            }
        }
        rows
    }

    /// A pick in the Project or Task type picker.
    pub(crate) fn schedule_pick(&mut self, field: &str, value: &str, cx: &mut Context<Self>) {
        let key = if field == K_PROJECT_PICK {
            "set.schedules.project"
        } else {
            "set.schedules.type"
        };
        self.pick_schedules(key, value, cx);
    }

    /// The picker's list closed: the keys go back to its trigger.
    pub(crate) fn schedule_pick_closed(&mut self, field: &str) {
        let stop = self
            .ledger
            .editor
            .handles
            .borrow()
            .get(&format!("sched-pick:{field}"))
            .map(|(stop, _)| *stop);
        if let Some(stop) = stop {
            self.take_schedule_stop(stop);
        }
    }

    /// A press at `at` is on the picker's trigger.
    pub(crate) fn schedule_pick_contains(&self, field: &str, at: Point<Pixels>) -> bool {
        let st = &self.ledger.editor;
        let Some((stop, _)) = st.handles.borrow().get(&format!("sched-pick:{field}")).cloned()
        else {
            return false;
        };
        st.sheet_bounds
            .borrow()
            .iter()
            .any(|(s, bounds)| *s == stop && bounds.get().contains(&at))
    }

    /// The Skipper of the schedule: a Kit Combobox. Its text filters the list.
    fn schedule_skipper_box(&self, owner: &str, cx: &Context<Self>) -> AnyElement {
        let st = &self.ledger.editor;
        let making = st.making();
        if !making {
            st.stop(Stop::Field(K_SKIPPER));
        }
        let mark = (!making).then(|| self.sheet_marker()).flatten();
        let name = self.schedule_skipper_value().unwrap_or_default();
        // The list is as wide as the panel's field. The sheet's field has no fixed width.
        let width = if self.mission.open {
            360.
        } else {
            (self.ledger_panel_width() - crate::ledger::RAIL - 32.).max(240.)
        };
        let inline = Inline {
            lead: Some(self.face((owner != "grand").then_some(owner), 20.)),
            mark,
            width,
            // One list at most: the page in sight has it.
            front: st.in_sheet.get() == self.mission.open,
        };
        div()
            .flex_1()
            .min_w(px(220.))
            .h(px(28.))
            .when(!making, |d| {
                d.on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.input_focus = Some(K_SKIPPER.to_owned());
                        cx.notify();
                    }),
                )
            })
            .child(self.inline_choice(K_SKIPPER, &name, tr("schedules.filterSkippers"), inline, cx))
            .into_any_element()
    }

    /// The name of the Skipper the open schedule goes to.
    pub(crate) fn schedule_skipper_value(&self) -> Option<String> {
        match self.ledger.editor.form.as_ref()?.target.as_ref()? {
            Target::Skipper(owner) => Some(
                self.sched_skippers()
                    .into_iter()
                    .find(|c| c.0 == *owner)
                    .map_or_else(|| self.sched_skipper_name(owner), |c| c.2),
            ),
            Target::Type { .. } => None,
        }
    }

    /// A press at `at` is on the Skipper field.
    pub(crate) fn schedule_skipper_contains(&self, at: Point<Pixels>) -> bool {
        self.ledger
            .editor
            .sheet_bounds
            .borrow()
            .iter()
            .any(|(stop, bounds)| *stop == Stop::Field(K_SKIPPER) && bounds.get().contains(&at))
    }

    /// The Skippers of the Host in groups: the ones whose schedules ran last,
    /// the Skiff agent, each fleet's Skipper, then each project's.
    pub(crate) fn schedule_skipper_options(&self) -> Vec<OptionRow> {
        let st = &self.ledger.editor;
        let owner = match st.form.as_ref().and_then(|f| f.target.as_ref()) {
            Some(Target::Skipper(owner)) => owner.as_str(),
            _ => "",
        };
        let all = self.sched_skippers();
        // Each row says whether its Skipper runs. A fleet Skipper that does
        // not run while project Skippers run says what starting it does.
        let state = |key: &str| match self.sched_skipper_live(key) {
            Some(s) => self.skipper_word(s, key).1,
            None if key
                .strip_prefix("fleet:")
                .is_some_and(|f| self.sched_fleet_split(f)) =>
            {
                tr("schedules.skipperTakesOver").to_owned()
            }
            None => tr("skippers.wordOff").to_owned(),
        };
        let row = |c: &(String, String, String), group: &str| OptionRow {
            label: c.2.clone(),
            value: c.0.clone(),
            hint: state(&c.0),
            selected: c.0 == owner,
            group: group.to_owned(),
            face: Some(c.0.clone()),
            ..Default::default()
        };
        // The newest run of each Skipper's schedules, or when a schedule with no run was made.
        let mut used: Vec<(&str, &str)> = st
            .list
            .iter()
            .filter(|s| s.schedule.target.as_deref() == Some("skipper"))
            .map(|s| {
                let at = s
                    .runs
                    .first()
                    .map_or(s.schedule.created_at.as_str(), |r| r.row.sent_at.as_str());
                (at, s.schedule.owner.as_deref().unwrap_or("grand"))
            })
            .collect();
        used.sort_by(|a, b| b.0.cmp(a.0));
        let mut recent: Vec<&(String, String, String)> = Vec::new();
        for (_, who) in used {
            if recent.len() < 3
                && !recent.iter().any(|c| c.0 == who)
                && let Some(c) = all.iter().find(|c| c.0 == who)
            {
                recent.push(c);
            }
        }
        let mut rows: Vec<OptionRow> = Vec::new();
        // A short list has each Skipper in sight: it needs no second place for one.
        if all.len() > recent.len() + 2 {
            rows.extend(recent.iter().map(|c| row(c, tr("schedules.group.recent"))));
        }
        rows.extend(all.iter().map(|c| {
            let group = if c.0 == "grand" {
                self.main_name.as_str()
            } else if c.0.starts_with("fleet:") {
                tr("schedules.group.fleets")
            } else {
                tr("schedules.group.projects")
            };
            row(c, group)
        }));
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::day_letters;

    /// The Days items show two letters, Sunday as day 0.
    #[test]
    fn days_show_two_letters() {
        let week: Vec<String> = (0..7).map(day_letters).collect();
        assert_eq!(week, ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"]);
    }
}
