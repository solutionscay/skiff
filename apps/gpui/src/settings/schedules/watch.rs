//! The watch view of a saved schedule: its state, when it runs and for whom,
//! its task and its last runs. Edit schedule opens the fields.
use super::{
    Form, K_COUNT, K_CRON, K_DAY, K_HOURS, K_MINUTES, K_NAME, K_PROJECT_PICK, K_SKIPPER, K_TEXT,
    K_TYPE_PICK, RUNS, cadence, date_time, target_project,
};
use crate::{
    Keys, Workspace,
    i18n::{self, tr},
    icons,
    settings::kit::Btn,
    tree::rgba_of,
};
use gpui::{
    AnyElement, Context, FontWeight, SharedString, Window, base::Collapsible, div, prelude::*, px,
    rgb, svg,
};
use skiff_client::{
    ledger::Row,
    schedule::{Summary, cron},
};

/// The width of `text` in the page's 13px face.
fn text_width(window: &Window, text: &str) -> f32 {
    let run = gpui::TextRun {
        len: text.len(),
        font: gpui::font("Inter"),
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(text.to_owned().into(), px(13.), &[run], None);
    f32::from(line.width()).ceil()
}

/// Now, in seconds since the epoch.
pub(super) fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// The local day number and weekday of a time: days since the epoch, and 0 for Sunday.
pub(super) fn local_day(t: i64) -> Option<(i64, usize)> {
    let tt = t as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are valid for the call.
    let ok = unsafe { libc::localtime_r(&tt, &mut tm) };
    if ok.is_null() {
        return None;
    }
    let local = t + tm.tm_gmtoff as i64;
    Some((local.div_euclid(86_400), tm.tm_wday as usize))
}

/// A time within a week of now as its weekday and clock: "Mon 3:00 AM".
fn week_words(t: i64, c24: bool) -> Option<String> {
    let (day, wday) = local_day(t)?;
    let (today, _) = local_day(now())?;
    ((day - today).abs() < 7).then(|| {
        format!(
            "{} {}",
            i18n::weekday(wday, false),
            clock_of(t, c24).unwrap_or_default()
        )
    })
}

/// A local date in the app's words: "Jan 14".
pub(super) fn day_words(t: i64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let short = cron::short_time(t);
    let mut parts = short.split(' ');
    let (Some(month), Some(day)) = (parts.next(), parts.next()) else {
        return String::new();
    };
    MONTHS
        .iter()
        .position(|m| *m == month)
        .map_or_else(String::new, |i| i18n::month_day(i, day))
}

/// The local day of a time, as `Nov 11`.
fn day_of(t: i64) -> String {
    let short = cron::short_time(t);
    let mut parts = short.split(' ');
    format!(
        "{} {}",
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or_default()
    )
}

/// The clock time of a local time: "9:20 AM" or "09:20".
pub(super) fn clock_of(t: i64, c24: bool) -> Option<String> {
    let short = cron::short_time(t);
    let (h, m) = short.split(' ').nth(2)?.split_once(':')?;
    Some(super::wall(h.parse().ok()?, m.parse().ok()?, c24))
}

/// A run's start: "Today 9:20 AM", "Yesterday 9:20 AM" or "Nov 11, 9:20 AM".
fn run_when(utc: &str, c24: bool) -> String {
    let Some(t) = cron::parse_utc(utc) else {
        return String::new();
    };
    let time = clock_of(t, c24).unwrap_or_default();
    let today = now();
    if day_of(t) == day_of(today) {
        i18n::arg("gpui.today", "time", &time)
    } else if day_of(t) == day_of(today - 86_400) {
        i18n::arg("time.yesterday", "time", &time)
    } else {
        week_words(t, c24)
            .or_else(|| date_time(utc, c24))
            .unwrap_or(time)
    }
}

/// A time of today as its clock only, else with its date.
fn at_words(utc: &str, c24: bool) -> String {
    match cron::parse_utc(utc) {
        Some(t) if day_of(t) == day_of(now()) => clock_of(t, c24).unwrap_or_default(),
        Some(t) => week_words(t, c24)
            .or_else(|| date_time(utc, c24))
            .unwrap_or_default(),
        None => String::new(),
    }
}

/// The Next run figure and the line under it. The figure is the clock, so a
/// narrow figure is never cut. The line has the day when it is not today:
/// this week's day with the countdown ("Sat · in 1 d 3 h"), a later date
/// alone ("Jan 20").
fn next_words(utc: &str, c24: bool) -> (String, String) {
    let countdown = || crate::ledger::countdown(utc).unwrap_or_default();
    let Some(t) = cron::parse_utc(utc) else {
        return (String::new(), String::new());
    };
    let clock = clock_of(t, c24).unwrap_or_default();
    if day_of(t) == day_of(now()) {
        return (clock, countdown());
    }
    let line = match (local_day(t), local_day(now())) {
        (Some((day, wday)), Some((today, _))) if (day - today).abs() < 7 => {
            format!("{} · {}", i18n::weekday(wday, false), countdown())
        }
        _ => day_words(t),
    };
    (clock, line)
}

/// How long a run took, or has taken while it runs: "6 min", "1 h 5 min".
fn run_length(row: &Row, open: bool) -> Option<String> {
    let start = cron::parse_utc(&row.sent_at)?;
    let end = if open {
        now()
    } else {
        cron::parse_utc(&row.updated_at)?
    };
    let minutes = ((end - start).max(0) + 30) / 60;
    Some(if minutes >= 60 {
        i18n::fill(
            tr("gpui.hoursMinutes"),
            &[
                ("h", &(minutes / 60).to_string()),
                ("m", &(minutes % 60).to_string()),
            ],
        )
    } else {
        i18n::arg("gpui.minutes", "n", minutes.max(1))
    })
}

/// The word of a run's status.
fn status_word(status: &str) -> &'static str {
    match status {
        "running" => tr("schedules.stateRunning"),
        "pending" => tr("gpui.runPending"),
        "failed" => tr("schedules.stateFailed"),
        "skipped" => tr("schedules.mark.skipped"),
        _ => tr("gpui.runDone"),
    }
}

/// The line of a run that failed: the note the ledger keeps with the run,
/// else with the agent step under it.
fn run_error(run: &skiff_client::schedule::RunView) -> Option<String> {
    if run.status != "failed" {
        return None;
    }
    let note = |r: &Row| {
        r.reference
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    };
    note(&run.row).or_else(|| {
        run.kids
            .iter()
            .filter(|k| k.ended_badly())
            .find_map(|k| note(k))
    })
}

impl Workspace {
    /// The saved schedule `uid` shows its watch view, with its saved values in
    /// the fields behind it. A change on the page is dropped.
    pub(crate) fn schedule_show_watch(&mut self, uid: &str) -> bool {
        let st = &mut self.ledger.editor;
        let Some(s) = st.list.iter().find(|s| s.schedule.uid == uid) else {
            return false;
        };
        // The task file does not change with the fields: keep what was read.
        let text = st
            .form
            .as_ref()
            .filter(|f| f.uid.as_deref() == Some(uid))
            .and_then(|f| f.saved_text.clone());
        let mut form = Form::saved(s);
        if let Some(text) = text {
            form.text = text.clone();
            form.saved_text = Some(text);
        }
        st.drafts.remove(&(st.socket.clone(), Some(uid.to_owned())));
        st.form = Some(form);
        st.prompt_read += 1;
        st.begin_controls();
        for key in [
            K_NAME,
            K_CRON,
            K_TEXT,
            K_COUNT,
            K_MINUTES,
            K_HOURS,
            K_DAY,
            K_SKIPPER,
            K_PROJECT_PICK,
            K_TYPE_PICK,
        ] {
            self.input_drop(key);
        }
        self.schedule_fields();
        self.series_scroll_top();
        self.ledger.stop = None;
        self.ledger.lit = None;
        self.keys = Keys::Ledger;
        true
    }

    /// Cancel or Save: the watch view again, with the task read again.
    pub(crate) fn schedule_leave_edit(&mut self, uid: &str, cx: &mut Context<Self>) {
        if self.schedule_show_watch(uid) {
            self.sched_load_task(uid.to_owned(), cx);
        } else {
            self.back_series();
        }
    }

    /// Edit schedule: the fields, with the schedule's values now.
    pub(crate) fn schedule_begin_edit(&mut self, uid: &str, cx: &mut Context<Self>) {
        if self.ledger.editor.page().flatten() != Some(uid) {
            self.show_series(Some(uid.to_owned()), cx);
        }
        if self.ledger.editor.page().flatten() != Some(uid) || !self.schedule_show_watch(uid) {
            return;
        }
        if let Some(f) = self.ledger.editor.form.as_mut() {
            f.editing = true;
        }
        self.refresh_schedule_preview(cx);
        cx.notify();
    }

    /// `.sw-row`: a label at the left and its value at the right. A value
    /// that does not fit beside its label goes under it at the full width;
    /// one too long even there ends in an ellipsis, whole in a tooltip.
    fn watch_row(
        &self,
        window: &Window,
        label: &str,
        lead: Option<AnyElement>,
        value: String,
    ) -> AnyElement {
        let t = self.tokens;
        // The page's width inside its 16px sides, beside the panel's rail.
        let room = self.ledger_panel_width() - crate::ledger::RAIL - 32.;
        let lead_w = if lead.is_some() { 16. + 6. } else { 0. };
        let beside = text_width(window, label) + 12. + lead_w + text_width(window, &value) <= room;
        let words = self.tip(
            div()
                .id(SharedString::from(format!("sw-value:{label}")))
                .min_w_0()
                .truncate()
                .child(value.clone()),
            value,
        );
        let label = div()
            .flex_none()
            .text_color(rgb(t.text_3))
            .child(label.to_owned());
        if beside {
            return div()
                .h(px(30.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(16.))
                .text_size(px(13.))
                .child(label)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(6.))
                        .text_color(rgb(t.text))
                        .children(lead)
                        .child(words),
                )
                .into_any_element();
        }
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(2.))
            .px(px(16.))
            .py(px(5.))
            .text_size(px(13.))
            .child(label)
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_color(rgb(t.text))
                    .children(lead)
                    .child(words),
            )
            .into_any_element()
    }

    /// One of the three figures under the name: a label, a value and a line.
    fn watch_stat(&self, label: &str, value: String, color: u32, line: String) -> AnyElement {
        let t = self.tokens;
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(t.text_3))
                    .child(label.to_owned()),
            )
            .child(
                div()
                    .truncate()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(color))
                    .child(value),
            )
            .child(
                div()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(rgb(t.text_3))
                    .child(line),
            )
            .into_any_element()
    }

    /// The state of a schedule that runs, failed, ended or is paused, as a
    /// word and its mark on a faint fill. Kit has no badge.
    fn watch_pill(&self, s: &Summary) -> Option<AnyElement> {
        let (word, color, icon) = self.series_parts(s);
        if !matches!(icon, "working" | "failed" | "pause" | "bell")
            && s.schedule.stop_reason.is_none()
        {
            return None;
        }
        // A failed last run shows its word only: the next time is in the figures.
        let word = if icon == "failed" {
            tr("schedules.stateFailed").to_owned()
        } else {
            word
        };
        Some(
            div()
                .id(SharedString::from(format!("sched-pill:{}", s.schedule.uid)))
                .role(gpui::Role::Status)
                .aria_label(word.clone())
                .mt(px(4.))
                .h(px(20.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(4.))
                .px(px(8.))
                .rounded(px(10.))
                .bg(rgba_of(color, 0.14))
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(color))
                .child(self.series_icon(icon, color))
                .child(word)
                .into_any_element(),
        )
    }

    /// Who gets the task, as rows: the session, the project and the task type.
    fn watch_target_rows(&self, window: &Window, s: &Summary) -> Vec<AnyElement> {
        let t = self.tokens;
        let sc = &s.schedule;
        let mut rows = Vec::new();
        let session = tr("gpui.session");
        match sc.target.as_deref() {
            Some("skipper") => {
                let owner = sc.owner.as_deref().unwrap_or("grand");
                rows.push(self.watch_row(
                    window,
                    session,
                    Some(self.face((owner != "grand").then_some(owner), 16.)),
                    self.sched_skipper_name(owner),
                ));
            }
            Some("type") => {
                rows.push(self.watch_row(
                    window,
                    session,
                    None,
                    tr("schedules.newSession").to_owned(),
                ));
            }
            Some("pane") => rows.push(self.watch_row(
                window,
                session,
                None,
                sc.pane.clone().unwrap_or_default(),
            )),
            _ => {}
        }
        if let Some(project) = sc
            .project
            .as_deref()
            .filter(|_| sc.target.as_deref() != Some("skipper"))
        {
            rows.push(self.watch_row(
                window,
                tr("schedules.project"),
                self.schedule_tag(Some(project)),
                project.to_owned(),
            ));
        }
        if let Some(kind) = sc
            .task_type
            .as_deref()
            .filter(|_| sc.target.as_deref() == Some("type"))
        {
            let lead = self
                .ledger
                .editor
                .tasks
                .iter()
                .flatten()
                .find(|x| x.name == kind)
                .map(|x| self.agent_glyph(&x.agent, x.command.as_deref(), 14.));
            rows.push(self.watch_row(window, tr("schedules.taskType"), lead, kind.to_owned()));
        }
        if let Some(command) = &sc.command {
            rows.push(
                div()
                    .min_h(px(30.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(16.))
                    .text_size(px(13.))
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(t.text_3))
                            .child(tr("schedules.command").to_owned()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_right()
                            .font_family("JetBrains Mono")
                            .text_size(px(12.))
                            .text_color(rgb(t.text))
                            .child(command.clone()),
                    )
                    .into_any_element(),
            );
        }
        rows
    }

    /// An agent's glyph in its color.
    pub(crate) fn agent_glyph(&self, agent: &str, command: Option<&str>, size: f32) -> AnyElement {
        let kind = icons::agent_id_kind(agent, command.unwrap_or_default());
        svg()
            .path(icons::path(kind))
            .size(px(size))
            .flex_none()
            .text_color(rgb(self.tokens.ink(icons::agent_color(kind))))
            .into_any_element()
    }

    /// The watch view of the open schedule.
    pub(crate) fn schedule_watch(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let st = &self.ledger.editor;
        let t = self.tokens;
        let c24 = !crate::timeset::hour12();
        let Some(f) = &st.form else {
            return div().into_any_element();
        };
        let Some(s) = f
            .uid
            .as_ref()
            .and_then(|u| st.list.iter().find(|s| &s.schedule.uid == u))
        else {
            return div().into_any_element();
        };
        let sc = &s.schedule;
        let mut body: Vec<AnyElement> = Vec::new();

        // The mark, the name and the state.
        let mark = match sc.target.as_deref() {
            Some("skipper") => {
                let owner = sc.owner.as_deref().unwrap_or("grand");
                self.face((owner != "grand").then_some(owner), 40.)
            }
            _ => self.series_lead(None, target_project(s)),
        };
        body.push(
            div()
                .flex_none()
                .flex()
                .items_start()
                .gap(px(12.))
                .px(px(16.))
                .pt(px(16.))
                .child(
                    div()
                        .flex_none()
                        .size(px(48.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(mark),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .items_start()
                        .pt(px(6.))
                        .child(
                            div()
                                .text_size(px(15.))
                                .line_height(px(20.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(t.text))
                                .child(sc.name.clone()),
                        )
                        .children(self.watch_pill(s)),
                )
                .into_any_element(),
        );
        if st.failed_uid.as_ref() == f.uid.as_ref()
            && let Some(e) = &st.error
        {
            body.push(
                div()
                    .px(px(16.))
                    .child(self.schedule_err(e))
                    .into_any_element(),
            );
        }

        // Last run, next run and the runs.
        let last = s
            .runs
            .iter()
            .find(|r| !matches!(r.status, "pending" | "running"));
        let (last_word, last_color, last_line) = match last {
            Some(r) => (
                status_word(r.status).to_owned(),
                if r.status == "failed" {
                    t.error_text
                } else {
                    t.text
                },
                [
                    Some(at_words(&r.row.sent_at, c24)),
                    run_length(&r.row, false),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · "),
            ),
            None => ("—".to_owned(), t.text_3, String::new()),
        };
        let (next_word, next_line) = if sc.stop_reason.is_some() {
            ("—".to_owned(), String::new())
        } else if sc.paused_at.is_some() {
            (tr("schedules.statePaused").to_owned(), String::new())
        } else if sc.continuous {
            (
                if s.open {
                    tr("gpui.afterThisRun").to_owned()
                } else {
                    tr("schedules.now").to_owned()
                },
                String::new(),
            )
        } else {
            match sc.next_at.as_deref() {
                Some(at) => next_words(at, c24),
                None => ("—".to_owned(), String::new()),
            }
        };
        let (runs_word, runs_line) = match sc.max_runs {
            Some(max) => (
                i18n::fill(
                    tr("gpui.countOf"),
                    &[("n", &sc.run_count.to_string()), ("max", &max.to_string())],
                ),
                i18n::arg("gpui.left", "n", (max - sc.run_count).max(0)),
            ),
            None => (sc.run_count.to_string(), String::new()),
        };
        body.push(
            div()
                .flex_none()
                .flex()
                .gap(px(12.))
                .px(px(16.))
                .pt(px(16.))
                .pb(px(if sc.max_runs.is_some() { 12. } else { 16. }))
                .child(self.watch_stat(
                    tr("schedules.colLastRun"),
                    last_word,
                    last_color,
                    last_line,
                ))
                .child(self.watch_stat(tr("schedules.colNextRun"), next_word, t.text, next_line))
                .child(self.watch_stat(tr("schedules.runs"), runs_word.clone(), t.text, runs_line))
                .into_any_element(),
        );
        if let Some(max) = sc.max_runs.filter(|m| *m > 0) {
            let percent = sc.run_count as f32 * 100. / max as f32;
            body.push(
                div()
                    .flex_none()
                    .px(px(16.))
                    .pb(px(16.))
                    .child(
                        self.progress_bar("sched-progress", runs_word, percent, t.text_3)
                            .h(px(4.))
                            .rounded(px(2.))
                            .overflow_hidden(),
                    )
                    .into_any_element(),
            );
        }

        // When and for whom.
        let route = self.hosts.generation;
        let edit_uid = sc.uid.clone();
        let edit = self.schedule_btn(
            format!("sched-edit:{}", sc.uid),
            tr("gpui.editSchedule"),
            Btn::Std,
            !st.busy(&sc.uid),
            cx,
            move |this, cx| {
                if this.hosts.generation == route {
                    this.schedule_begin_edit(&edit_uid, cx);
                }
            },
        );
        body.push(self.set_band(tr("gpui.scheduleBand"), "", vec![edit]));
        let mut rows = vec![self.watch_row(window, tr("gpui.frequency"), None, cadence(s, c24))];
        rows.extend(self.watch_target_rows(window, s));
        rows.push(self.watch_row(
            window,
            tr("gpui.stopAfter"),
            None,
            if sc.goal_check.is_some() {
                tr("gpui.untilGoal").to_owned()
            } else {
                match sc.max_runs {
                    Some(n) => i18n::arg(
                        if n == 1 {
                            "gpui.runs.one"
                        } else {
                            "gpui.runs.other"
                        },
                        "n",
                        n,
                    ),
                    None => tr("gpui.noLimit").to_owned(),
                }
            },
        ));
        if sc.target.is_some() {
            rows.push(self.watch_row(
                window,
                &i18n::arg("schedules.reportTo", "name", &self.main_name),
                None,
                if sc.report {
                    tr("schedules.report.each").to_owned()
                } else {
                    tr("schedules.report.failed").to_owned()
                },
            ));
        }
        body.push(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .py(px(6.))
                .children(rows)
                .into_any_element(),
        );

        // The task, two lines until Show all.
        if sc.target.is_some()
            && let Some(text) = f.saved_text.as_ref().filter(|x| !x.trim().is_empty())
        {
            let open = st.watch_open;
            let label = if open {
                tr("gpui.showLess")
            } else {
                tr("gpui.showTask")
            };
            let toggle = self
                .quiet_btn(
                    "sched-task-toggle",
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(label.to_owned())
                        .child(
                            svg()
                                .path(icons::path("chevron"))
                                .size(px(12.))
                                .text_color(rgb(t.text_3))
                                .when(open, |s| {
                                    s.with_transformation(gpui::Transformation::scale(gpui::size(
                                        1., -1.,
                                    )))
                                }),
                        )
                        .into_any_element(),
                    Some(Self::press(cx, |this, _, _, cx| {
                        this.ledger.editor.watch_open = !this.ledger.editor.watch_open;
                        cx.notify();
                    })),
                    false,
                    cx,
                )
                .h(px(40.))
                .aria_expanded(open);
            body.push(self.set_band(
                tr("gpui.taskInstructions"),
                "",
                vec![toggle.into_any_element()],
            ));
            let words = || {
                div()
                    .w_full()
                    .min_w_0()
                    .px(px(16.))
                    .py(px(12.))
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .text_color(rgb(t.text_2))
            };
            body.push(
                Collapsible::new()
                    .open(open)
                    .w_full()
                    .flex_none()
                    .when(!open, |c| {
                        c.child(words().line_clamp(2).text_ellipsis().child(text.clone()))
                    })
                    .content(words().child(text.clone()))
                    .into_any_element(),
            );
        }

        // The last runs. A click opens an open run's session, else the run's
        // row in Tasks, else its result.
        let shown: Vec<_> = s.runs.iter().take(RUNS).collect();
        body.push(self.set_band(tr("gpui.lastRuns"), &shown.len().to_string(), Vec::new()));
        if shown.is_empty() {
            body.push(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .text_size(px(13.))
                    .text_color(rgb(t.text_dim))
                    .child(tr("schedules.noRuns").to_owned())
                    .into_any_element(),
            );
        }
        let lit = self.lit_ledger_row();
        for run in shown {
            let open = matches!(run.status, "pending" | "running");
            let (color, icon) = match run.status {
                "running" => (t.working, "working"),
                "failed" => (t.error_text, "failed"),
                "pending" => (t.text_3, "none"),
                _ => (t.text_2, "ok"),
            };
            let word_color = if matches!(run.status, "running" | "failed") {
                color
            } else {
                t.text
            };
            let uid = run.row.uid.clone();
            let is_lit = lit == Some(uid.as_str());
            let goes = self.run_click_words(&uid);
            let error = run_error(run);
            let when = run_when(&run.row.sent_at, c24);
            let length = run_length(&run.row, open).unwrap_or_default();
            let name = [status_word(run.status), when.as_str(), length.as_str()]
                .into_iter()
                .filter(|w| !w.is_empty())
                .collect::<Vec<_>>()
                .join(", ");
            let row = div()
                .id(SharedString::from(format!("sched-run:{uid}")))
                .role(gpui::Role::Button)
                .aria_label(name)
                .flex_none()
                .flex()
                .flex_col()
                .justify_center()
                .min_h(px(32.))
                .px(px(16.))
                .when(goes.is_some(), |d| {
                    d.cursor_pointer().hover(|s| s.bg(t.hover()))
                })
                .when(is_lit, |d| {
                    d.bg(t.row_sel())
                        .border_l_2()
                        .border_color(rgb(t.sel_bar))
                        .pl(px(14.))
                })
                .child(
                    div()
                        .h(px(32.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(px(13.))
                        .child(
                            div()
                                .w(px(16.))
                                .flex_none()
                                .flex()
                                .justify_center()
                                .child(self.series_icon(icon, color)),
                        )
                        .child(
                            div()
                                .w(px(64.))
                                .flex_none()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(word_color))
                                .child(status_word(run.status).to_owned()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(rgb(t.text_2))
                                .child(when),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(12.))
                                .text_color(rgb(t.text_3))
                                .child(length),
                        ),
                )
                .children(error.map(|e| {
                    // Two lines at most; the whole line in its own tooltip.
                    self.tip(
                        div()
                            .id(SharedString::from(format!("sched-run-error:{uid}")))
                            .pl(px(24.))
                            .pb(px(8.))
                            .mt(px(-4.))
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .line_clamp(2)
                            .text_ellipsis()
                            .text_color(rgb(t.error_text))
                            .child(e.clone()),
                        e,
                    )
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.hosts.generation == route {
                        this.open_run_in_tasks(&uid, cx);
                        cx.notify();
                    }
                }));
            body.push(match goes {
                Some(words) => self.tip(row, words).into_any_element(),
                None => row.into_any_element(),
            });
        }

        div()
            .w_full()
            .flex_none()
            .flex()
            .flex_col()
            .pb(px(12.))
            .text_color(rgb(t.text_2))
            .map(|d| self.schedule_keys(d, cx))
            .children(body)
            .into_any_element()
    }
}
