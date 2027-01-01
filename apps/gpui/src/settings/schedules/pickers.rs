//! The When and For parts of a schedule's page: a Kit ToggleGroup for the
//! kind, then only the fields of that kind. The panel and the sheet show the same parts.
use super::{
    Form, K_CRON, K_DAY, K_HOURS, K_MINUTES, K_SKIPPER, State, Target, choice, days_of, hhmm,
    kind::{self, KINDS, Kind, Unit},
    when_words,
};
use crate::{
    Workspace,
    i18n::{self, tn, tr},
    inputs::{Inline, Look, OptionRow},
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
                .child(i18n::weekday(day as usize, false));
            self.schedule_member_style(toggle, selected, stop, cx)
        });
        ToggleGroup::new("sched-days-group")
            .aria_label(tr("schedules.days"))
            .relative()
            .flex_none()
            .mt(px(8.))
            .flex()
            .flex_wrap()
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

    /// The When part: the kind, the fields of that kind, then when it runs in words.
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
            .map(|k| Pick {
                value: k.id(),
                label: kind_label(*k).to_owned(),
                on: *k == f.kind,
                off: *k == Kind::Continuous && !continuous,
            })
            .collect();
        let mut body = vec![self.schedule_toggles(
            "sched-kind",
            tr("schedules.when"),
            "set.schedules.every",
            kinds,
            cx,
        )];
        if f.kind == Kind::Continuous {
            return body;
        }
        let word = |text: &str| div().flex_none().child(text.to_owned()).into_any_element();
        let row = |parts: Vec<AnyElement>| {
            div()
                .mt(px(8.))
                .flex_none()
                .child(self.schedule_sentence(parts))
                .into_any_element()
        };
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
                body.push(row(vec![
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
                ]));
            }
            When::Day { at } | When::Weekday { at } | When::Week { at, .. } => {
                if f.kind == Kind::Weekly {
                    body.push(self.schedule_days(days_of(&w), cx));
                }
                body.push(row(vec![word(tr("schedules.lead.at")), time(*at)]));
            }
            When::Month { at, .. } => {
                body.push(row(vec![
                    word(tr("schedules.lead.onDay")),
                    self.schedule_number(K_DAY, window, cx),
                    word(tr("schedules.at")),
                    time(*at),
                ]));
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
                let units = [(Unit::Minutes, 30), (Unit::Hours, 1)]
                    .into_iter()
                    .map(|(u, first)| {
                        let count = if u == unit { n } else { first };
                        choice("set.schedules.unit", u.id(), unit_word(u, count), u == unit)
                    })
                    .collect();
                let mut parts = vec![
                    word(tr("schedules.everyWord")),
                    self.schedule_number(
                        if unit == Unit::Hours {
                            K_HOURS
                        } else {
                            K_MINUTES
                        },
                        window,
                        cx,
                    ),
                    self.schedule_pk("unit", tr("schedules.unit"), unit_word(unit, n), units, cx),
                ];
                parts.extend(self.schedule_hours(*hours, c24, cx));
                body.push(row(parts));
                body.push(self.schedule_days(days_of(&w), cx));
            }
        }
        // The words of the list's cadence. A line with no words shows none.
        if Cron::parse(&f.cron).is_ok() {
            let words = when_words(&f.cron, &w.words(), c24);
            if words != f.cron.trim() {
                body.push(self.schedule_note(words));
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
        st: &State,
        fixed: bool,
        fresh: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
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
        let pair = |label: &str, value: AnyElement| {
            div()
                .max_w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .child(div().flex_none().child(label.to_owned()))
                .child(value)
                .into_any_element()
        };
        // A list with nothing to pick says so.
        let or_none = |mut list: Vec<super::Choice>, key: &'static str, none: &str| {
            if list.is_empty() {
                let mut c = choice(key, "", none, false);
                c.off = true;
                list.push(c);
            }
            list
        };
        match now {
            Target::Skipper(owner) => parts.push(self.schedule_skipper_box(owner, cx)),
            Target::Type { project, kind } => {
                let project_el = if fixed {
                    div()
                        .flex_none()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(t.text))
                        .child(project.clone())
                        .into_any_element()
                } else {
                    let list = self
                        .projects
                        .iter()
                        .filter(|p| !p.closed)
                        .map(|p| {
                            choice(
                                "set.schedules.project",
                                p.name.clone(),
                                p.name.clone(),
                                p.name == *project,
                            )
                        })
                        .collect();
                    self.schedule_pk(
                        "project",
                        tr("schedules.project"),
                        if project.is_empty() {
                            tr("schedules.chooseProject").to_owned()
                        } else {
                            project.clone()
                        },
                        or_none(list, "set.schedules.project", tr("schedules.noProjects")),
                        cx,
                    )
                };
                // A type with an error starts nothing.
                let types = st
                    .tasks
                    .iter()
                    .flatten()
                    .filter(|x| x.error.is_none())
                    .map(|x| {
                        choice(
                            "set.schedules.type",
                            x.name.clone(),
                            x.name.clone(),
                            x.name == *kind,
                        )
                    })
                    .collect();
                let type_el = self.schedule_pk(
                    "type",
                    tr("schedules.taskType"),
                    if kind.is_empty() {
                        tr("schedules.chooseType").to_owned()
                    } else {
                        kind.clone()
                    },
                    or_none(types, "set.schedules.type", tr("schedules.noTypes")),
                    cx,
                );
                parts.push(pair(tr("schedules.project"), project_el));
                parts.push(pair(tr("schedules.taskType"), type_el));
            }
        }
        self.schedule_sentence(parts)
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
            (self.ledger_panel_width() - 32.).max(240.)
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
        let row = |c: &(String, String, String), group: &str| OptionRow {
            label: c.2.clone(),
            value: c.0.clone(),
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
