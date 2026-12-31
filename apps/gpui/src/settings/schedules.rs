//! One draft per Host and schedule, shared by Settings, Ledger and Mission.
//! Only Save submits the draft to the Host.
mod draft;
mod focus;
mod sheet;
mod time;
use crate::i18n;
use draft::{K_COUNT, Limits};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    rc::Rc,
    sync::Arc,
};

use gpui::{
    AnyElement, Bounds, Context, FocusHandle, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Pixels, Point, Styled, Window, base::Button, div, phi, prelude::FluentBuilder,
    px, rgb, svg,
};
use skiff_client::{
    host::{HostConnection, data},
    ledger,
    schedule::{
        self, Summary, When,
        cron::{self, WEEK},
        when::{ALL_DAYS, MON_FRI},
    },
    skipper,
};
use skiff_core::{
    project::{AgentInfo, ProjectError},
    session::SessionInfo,
    tasks::{self, TaskType},
};
use skiff_host_api::{Capability, HostFileScope, HostSchedule};

use super::{
    kit::{Btn, Col, SelectOption},
    stops::Kind,
};
use crate::i18n::{fill, tr};
use crate::{
    Workspace, icons,
    inputs::Look,
    ledger::Stop,
    tree::rgba_of,
    ui::{Act, Confirm, CtxMenu, Entry, Item},
};

/// `.set-table.g-sched .set-row`: the mark, Name, When, Target, Next run, Last run, the buttons.
const COLS: [Col; 7] = [
    Col::W(40.),
    Col::W(170.),
    Col::Grow,
    Col::W(190.),
    Col::W(130.),
    Col::W(130.),
    Col::W(300.),
];

const K_NAME: &str = "set.schedules.name";
const K_CRON: &str = "set.schedules.cron";
pub(crate) const K_TEXT: &str = "set.schedules.text";

/// Who gets a schedule's task. An empty project or type: not picked yet.
#[derive(Clone, PartialEq)]
enum Target {
    /// A Skipper by its owner key: `grand`, `fleet:<fleet>` or a project.
    Skipper(String),
    /// A new session of a task type in a project.
    Type { project: String, kind: String },
}

/// A command of `skiff schedule` that takes only the schedule.
#[derive(Clone, Copy, PartialEq)]
enum Do {
    RunNow,
    Pause,
    Resume,
    Rm,
}

impl Do {
    fn word(self) -> &'static str {
        match self {
            Do::RunNow => "run-now",
            Do::Pause => "pause",
            Do::Resume => "resume",
            Do::Rm => "rm",
        }
    }
}

/// One call of `skiff schedule`. The calls run one at a time, in order.
enum Job {
    Act {
        uid: String,
        act: Do,
    },
    Save {
        uid: Option<String>,
        args: Vec<String>,
    },
}

/// The page of one schedule, or of a new one.
#[derive(Default)]
struct Form {
    /// `None`: a new schedule. Nothing goes to skiffd before Save.
    uid: Option<String>,
    original: Option<schedule::Schedule>,
    scroll: gpui::ScrollHandle,
    preview: Option<draft::Preview>,
    limits: Limits,
    save_error: Option<String>,
    /// The values on the page.
    name: String,
    cron: String,
    text: String,
    /// `None`: a named pane or no agent step, which the page does not change.
    target: Option<Target>,
    /// The person picked Custom for When.
    custom: bool,
    /// Keep the day buttons visible when a weekly edit matches a preset.
    editing_days: bool,
    /// The last target of each kind: a change of kind and back keeps the picks.
    kept_skipper: Option<Target>,
    kept_type: Option<Target>,
    /// The task in its file. `None`: not read yet.
    saved_text: Option<String>,
    /// The person changed the task: a read does not replace it.
    text_typed: bool,
    text_err: Option<String>,
    /// Save in progress.
    making: bool,
}

impl Form {
    fn when(&self) -> When {
        if self.custom {
            When::Custom(self.cron.clone())
        } else {
            When::from_cron(&self.cron)
        }
    }
}

enum Source {
    Local(String),
    Host(Arc<HostConnection>),
}

/// Each Host's Ledger and Settings share one queue. Only one editor is visible.
/// A parked draft keeps receiving the results of its own saves.
#[derive(Default)]
pub struct State {
    pub(crate) list: Vec<Summary>,
    controls: RefCell<Vec<(Stop, Option<FocusHandle>)>>,
    members: RefCell<Vec<(Stop, FocusHandle)>>,
    clock_focus: Rc<RefCell<Option<FocusHandle>>>,
    handles: RefCell<HashMap<String, (Stop, FocusHandle)>>,
    // Only the sheet body scrolls. The header and footer stay in place.
    sheet_bounds: RefCell<Vec<(Stop, Rc<Cell<Bounds<Pixels>>>)>>,
    /// Host socket and schedule uid. None is the Host's New draft.
    drafts: HashMap<(String, Option<String>), Form>,
    failed_uid: Option<String>,
    socket: String,
    /// The line of the last change that failed, and of a list that was not read.
    error: Option<String>,
    pub(crate) read_error: Option<String>,
    /// The task types and the project names in the config. `None`: not read.
    tasks: Option<Vec<TaskType>>,
    projects: Option<Vec<String>>,
    /// `[appearance] clock = "24"`. Else times show as "2:05 PM".
    clock24: bool,
    form: Option<Form>,
    // Bind each call to the Host where the person made the edit.
    queue: VecDeque<(Source, Job)>,
    running: bool,

    /// The schedules with a call in the queue.
    acting: Vec<String>,
    /// The newest read of the list.
    pub(crate) asked: u64,
    prompt_read: u64,
}

impl State {
    /// Replies from the previous connection cannot complete these jobs.
    /// Keep the cached list and drafts, but never replay a write.
    pub(crate) fn disconnected(&mut self) {
        self.queue.clear();
        self.running = false;
        self.acting.clear();
        self.asked += 1;
        self.prompt_read += 1;
        for form in self.form.iter_mut().chain(self.drafts.values_mut()) {
            form.making = false;
            form.preview = None;
        }
    }

    pub(crate) fn making(&self) -> bool {
        self.form.as_ref().is_some_and(|f| f.making)
    }

    pub(crate) fn begin_controls(&self) {
        self.controls.borrow_mut().clear();
        self.members.borrow_mut().clear();
        self.sheet_bounds.borrow_mut().clear();
    }
    pub(crate) fn reveal_sheet_stop(&self, stop: Stop) {
        if let Some(f) = &self.form {
            self.reveal_control(stop, &f.scroll);
        }
    }

    pub(crate) fn reveal_control(&self, stop: Stop, scroll: &gpui::ScrollHandle) {
        if let Some((_, bounds)) = self.sheet_bounds.borrow().iter().find(|(s, _)| *s == stop) {
            super::stops::show(scroll, bounds.get());
        }
    }

    pub(crate) fn stops(&self) -> Vec<Stop> {
        self.controls.borrow().iter().map(|(s, _)| *s).collect()
    }
    fn stop(&self, stop: Stop) {
        self.controls.borrow_mut().push((stop, None));
    }

    /// None is the list. Some(None) is the new schedule.
    pub(crate) fn page(&self) -> Option<Option<&str>> {
        self.form.as_ref().map(|f| f.uid.as_deref())
    }
    fn draft(&self, uid: &str) -> Option<&Form> {
        self.form
            .as_ref()
            .filter(|f| f.uid.as_deref() == Some(uid))
            .or_else(|| {
                self.drafts
                    .get(&(self.socket.clone(), Some(uid.to_owned())))
            })
    }
    pub(crate) fn failure(&self, uid: &str) -> Option<&str> {
        if self.failed_uid.as_deref() == Some(uid) && self.error.is_some() {
            return self.error.as_deref();
        }
        let f = self.draft(uid)?;
        f.save_error.as_deref().or(f.text_err.as_deref())
    }
}

/// One read of the page's data.
struct Read {
    list: Result<Vec<Summary>, String>,
    tasks: Option<Vec<TaskType>>,
    projects: Option<Vec<String>>,
    clock24: bool,
}

/// A line of a picker's menu: the pick goes to the page as `key` and `value`.
#[derive(Clone)]
struct Choice {
    key: &'static str,
    value: String,
    label: String,
    on: bool,
    off: bool,
}

fn choice(
    key: &'static str,
    value: impl Into<String>,
    label: impl Into<String>,
    on: bool,
) -> Choice {
    Choice {
        key,
        value: value.into(),
        label: label.into(),
        on,
        off: false,
    }
}

fn menu_of(title: &str, choices: &[Choice], at: Point<Pixels>, pc: u32) -> CtxMenu {
    CtxMenu {
        title: title.to_owned(),
        entries: choices
            .iter()
            .map(|c| {
                Entry::Item(Item {
                    icon: c.on.then_some("indicators-check"),
                    glyph: false,
                    flip: false,
                    label: c.label.clone(),
                    hint: String::new(),
                    key: None,
                    danger: false,
                    disabled: c.off,
                    act: Act::Pick(c.key.to_owned(), c.value.clone()),
                })
            })
            .collect(),
        at,
        lit: choices.iter().position(|c| c.on).unwrap_or(0),
        pc,
        ..Default::default()
    }
}

// ---- Reads, off the window's thread ----

/// The shared editor uses the client's summary. Database-only fields have
/// no wire value. Every action addresses a schedule by uid.
pub(crate) fn host_list(list: Vec<HostSchedule>) -> Vec<Summary> {
    fn status(word: &str) -> Option<&'static str> {
        ["pending", "running", "failed", "succeeded", "skipped"]
            .into_iter()
            .find(|&s| s == word)
    }

    list.into_iter()
        .map(|s| Summary {
            schedule: schedule::Schedule {
                id: 0,
                uid: s.uid,
                name: s.name,
                cron: s.cron,
                continuous: s.continuous,
                max_runs: s.max_runs,
                goal_check: s.goal_check,
                run_count: s.run_count,
                stop_reason: s.stop_reason,
                last_check: s.last_check,
                command: s.command,
                timeout: s.timeout,
                gate: s.gate,
                target: s.target,
                project: s.project,
                task_type: s.task_type,
                pane: s.pane,
                owner: s.owner,
                paused_at: s.paused_at,
                created_at: String::new(),
                next_at: s.next_at,
                skipped: 0,
                last_skip_at: None,
            },
            when: s.when,
            custom: s.custom,
            next: s.next,
            last: s.last.as_deref().and_then(status),
            open: s.open,
            prompt_file: s.prompt_file,
            prompt: s.prompt,
            runs: s
                .runs
                .into_iter()
                .map(|r| schedule::RunView {
                    row: crate::side::host_task(r.row),
                    status: status(&r.status).unwrap_or(""),
                    at: r.at,
                    kids: r.kids.into_iter().map(crate::side::host_task).collect(),
                })
                .collect(),
        })
        .collect()
}

async fn read_host(c: &HostConnection, projects: Vec<String>) -> Read {
    let list = data::schedule_list(c)
        .await
        .map(host_list)
        .map_err(|e| e.to_string());
    let tasks = data::skipper_settings(c).await.ok().map(|settings| {
        settings
            .tasks
            .into_iter()
            .map(|t| TaskType {
                name: t.name,
                agent: t.agent,
                model: t.model,
                file: t.file.into(),
                instructions: t.instructions,
                command: t.command,
                error: t.error,
            })
            .collect()
    });
    Read {
        list,
        tasks,
        projects: Some(projects),
        clock24: !crate::timeset::hour12(),
    }
}

/// Every schedule, as `schedule_list` of skiff-host reads them from the ledger.
pub(crate) fn read_list(all: &[SessionInfo]) -> Result<Vec<Summary>, String> {
    let file = ledger::path().map_err(|e| format!("{e:#}"))?;
    if !file.try_exists().map_err(|e| e.to_string())? {
        return Ok(Vec::new());
    }
    let db = ledger::open_read(&file).map_err(|e| format!("{e:#}"))?;
    let dir = file
        .parent()
        .ok_or_else(|| i18n::tr("gpui.noLedgerFolder").to_owned())?;
    schedule::summaries(&db, dir, Some(all), 20).map_err(|e| format!("{e:#}"))
}

/// The task types, the project names and the clock, from the config.
fn read_lists() -> (Option<Vec<TaskType>>, Option<Vec<String>>, bool) {
    let cfg = skiff_core::config::load().ok();
    let tasks = cfg.as_ref().and_then(|c| {
        let dir = skipper::configured(c).ok()?;
        Some(tasks::resolve(
            &c.skiff_agent.tasks,
            &skiff_core::project::agents(),
            &dir,
        ))
    });
    let projects = cfg
        .as_ref()
        .map(|c| c.projects.iter().map(|p| p.name.clone()).collect());
    let clock24 = !crate::timeset::hour12();
    (tasks, projects, clock24)
}

fn read_all(all: &[SessionInfo]) -> Read {
    let (tasks, projects, clock24) = read_lists();
    Read {
        list: read_list(all),
        tasks,
        projects,
        clock24,
    }
}

/// The task of schedule `uid`, from its file.
fn read_task(uid: &str) -> Result<String, String> {
    let file = ledger::path().map_err(|e| format!("{e:#}"))?;
    let dir = file
        .parent()
        .ok_or_else(|| i18n::tr("gpui.noLedgerFolder").to_owned())?;
    let path = schedule::prompt_file(dir, uid).map_err(|e| e.to_string())?;
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    Ok(schedule::prompt_of(&text).unwrap_or_default())
}

/// `skiff schedule ARGS`, as `schedule_call` of skiff-host runs it. The error is the CLI's line.
fn call(socket: &str, args: &[String]) -> Result<(), String> {
    let Some(skiff) = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join("skiff")))
        .filter(|p| p.is_file())
    else {
        return Err(i18n::tr("gpui.cliMissing").to_owned());
    };
    schedule::check_cli(&skiff, args).map_err(|e| format!("{e:#}"))?;
    let out = std::process::Command::new(skiff)
        .arg("--socket")
        .arg(socket)
        .arg("schedule")
        .args(args)
        .arg("--person")
        .env_remove("SKIFF_SESSION")
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| {
            format!(
                "{}: {e}",
                i18n::local(
                    "cannot run skiff schedule",
                    "no se puede ejecutar skiff schedule",
                    "无法运行 skiff schedule"
                )
            )
        })?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    let line = err
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or(i18n::tr("gpui.scheduleFailed"));
    Err(line.trim().trim_start_matches("skiff: ").to_owned())
}

/// `targetFaults`: what keeps a target from its run, with `true` for a pick
/// that is only missing. A list that is `None` says nothing.
fn target_faults(
    x: &Target,
    projects: Option<&[String]>,
    types: Option<&[TaskType]>,
    agents: Option<&[AgentInfo]>,
    no_folder: &[String],
) -> Vec<(String, bool)> {
    let Target::Type { project, kind } = x else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if project.is_empty() {
        out.push((tr("schedules.chooseProject").to_owned(), true));
    } else if projects.is_some_and(|p| !p.iter().any(|n| n == project)) {
        out.push((
            fill(tr("schedules.projectGone"), &[("name", project)]),
            false,
        ));
    } else if no_folder.iter().any(|n| n == project) {
        out.push((
            fill(tr("schedules.folderGone"), &[("name", project)]),
            false,
        ));
    }
    let found = types.and_then(|t| t.iter().find(|y| y.name == *kind));
    if kind.is_empty() {
        out.push((tr("schedules.chooseType").to_owned(), true));
    } else if types.is_some() && found.is_none() {
        out.push((fill(tr("schedules.typeGone"), &[("name", kind)]), false));
    } else if let Some(y) = found
        && y.command.is_none()
    {
        // A type with no command starts nothing.
        let why = y.error.as_deref().unwrap_or_default();
        out.push((
            fill(tr("schedules.typeBroken"), &[("name", kind), ("why", why)])
                .trim()
                .to_owned(),
            false,
        ));
    } else if let Some(y) = found
        && agents.is_some_and(|a| a.iter().any(|a| a.id == y.agent && !a.installed))
    {
        out.push((
            fill(
                tr("schedules.agentGone"),
                &[("agent", &y.agent), ("name", kind)],
            ),
            false,
        ));
    }
    out
}

/// Check the current target before starting a fresh pane.
fn check_run(uid: &str, all: &[SessionInfo], no_folder: &[String]) -> Result<(), String> {
    let s = read_list(all)?
        .into_iter()
        .find(|s| s.schedule.uid == uid)
        .ok_or_else(|| tr("gpui.scheduleFailed").to_owned())?;
    if s.schedule.target.as_deref() != Some("type") {
        return Ok(());
    }
    let (types, projects, _) = read_lists();
    let agents = skiff_core::project::agents();
    let x = Target::Type {
        project: s.schedule.project.unwrap_or_default(),
        kind: s.schedule.task_type.unwrap_or_default(),
    };
    let texts: Vec<String> = target_faults(
        &x,
        projects.as_deref(),
        types.as_deref(),
        Some(agents.as_slice()),
        no_folder,
    )
    .into_iter()
    .map(|f| f.0)
    .collect();
    if texts.is_empty() {
        Ok(())
    } else {
        Err(texts.join(" "))
    }
}

// ---- Words and times ----

/// `wallClock`: "09:00" or "9:00 AM".
fn wall(h: u8, m: u8, clock24: bool) -> String {
    let h = h % 24;
    if clock24 {
        return format!("{h:02}:{m:02}");
    }
    i18n::clock12(h.into(), m.into())
}

/// A cron time. Hour 24 is the end of a day's window.
fn hhmm(at: (u8, u8), clock24: bool) -> String {
    if at.0 == 24 && clock24 {
        "24:00".to_owned()
    } else {
        wall(at.0, at.1, clock24)
    }
}

/// `dateTime` of a UTC stamp, in local time: "Nov 11, 1:30 AM".
pub(crate) fn date_time(utc: &str, clock24: bool) -> Option<String> {
    let short = cron::short_time(cron::parse_utc(utc)?);
    let mut parts = short.split(' ');
    let (month, day, time) = (parts.next()?, parts.next()?, parts.next()?);
    let (h, m) = time.split_once(':')?;
    Some(format!(
        "{}, {}",
        i18n::month_day(
            [
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"
            ]
            .iter()
            .position(|m| *m == month)?,
            day
        ),
        wall(h.parse().ok()?, m.parse().ok()?, clock24)
    ))
}

/// `listWords`: "Mon", "Mon and Wed", "Mon, Wed, and Fri".
fn list_words(words: &[String]) -> String {
    match words {
        [] => String::new(),
        [one] => one.clone(),
        [a, b] => format!("{a}{}{b}", i18n::local(" and ", " y ", "和")),
        [rest @ .., last] => format!(
            "{}{}{last}",
            rest.join(i18n::local(", ", ", ", "、")),
            i18n::local(", and ", " y ", "和")
        ),
    }
}

/// `whenWords`: when a cron line runs, in the app's words and clock.
/// `other`: skiff's own words, for a cron line no words here show.
pub(crate) fn when_words(line: &str, other: &str, c24: bool) -> String {
    if line == "@hourly" {
        return tr("schedules.runs.hourly").to_owned();
    }
    match When::from_cron(line) {
        When::Day { at } => fill(tr("schedules.runs.day"), &[("at", &hhmm(at, c24))]),
        When::Weekday { at } => fill(tr("schedules.runs.weekday"), &[("at", &hhmm(at, c24))]),
        When::Week { days, at } => {
            let on: Vec<&(u8, &str, &str)> =
                WEEK.iter().filter(|d| days & (1u8 << d.0) != 0).collect();
            let one = on.len() == 1;
            let names: Vec<String> = on
                .iter()
                .map(|d| i18n::weekday(d.0 as usize, one).to_owned())
                .collect();
            fill(
                tr("schedules.runs.week"),
                &[("days", &list_words(&names)), ("at", &hhmm(at, c24))],
            )
        }
        When::Month { day, at } => fill(
            tr("schedules.runs.month"),
            &[("days", &day.to_string()), ("at", &hhmm(at, c24))],
        ),
        When::Interval {
            minutes,
            window,
            days,
        } => {
            let every = if minutes == 60 {
                tr("schedules.runs.hourly").to_owned()
            } else {
                let interval = if minutes < 60 {
                    format!("{minutes}m")
                } else {
                    format!("{}h", minutes / 60)
                };
                every_label(&interval)
            };
            let hours = window
                .map(|(a, z)| format!("{}–{}", hhmm((a, 0), c24), hhmm((z, 0), c24)))
                .unwrap_or_default();
            let on = if days == ALL_DAYS {
                String::new()
            } else if days == MON_FRI {
                tr("schedules.monFri").to_owned()
            } else {
                WEEK.iter()
                    .filter(|d| days & (1u8 << d.0) != 0)
                    .map(|d| i18n::weekday(d.0 as usize, false))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            [every, hours, on]
                .into_iter()
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
                .join(", ")
        }
        When::Custom(c) => {
            // A fixed time on listed days of the month: "15 9 1,15 * *".
            let f: Vec<&str> = c.split_whitespace().collect();
            let num = |s: &str, hi: u8| {
                (s.len() <= 2 && s.bytes().all(|b| b.is_ascii_digit()))
                    .then(|| s.parse::<u8>().ok())
                    .flatten()
                    .filter(|n| *n <= hi)
            };
            if f.len() != 5 || f[3] != "*" || f[4] != "*" {
                return other.to_owned();
            }
            let days: Option<Vec<String>> = f[2]
                .split(',')
                .map(|d| num(d, 31).filter(|n| *n > 0).map(|n| n.to_string()))
                .collect();
            match (num(f[1], 23), num(f[0], 59), days) {
                (Some(h), Some(m), Some(days)) => fill(
                    tr("schedules.runs.month"),
                    &[("days", &list_words(&days)), ("at", &hhmm((h, m), c24))],
                ),
                _ => other.to_owned(),
            }
        }
    }
}

/// The first picker's value: `day`, `weekday`, `week`, `month`, `30m`, `2h` or `custom`.
fn every(w: &When) -> String {
    match w {
        When::Day { .. } => "day".to_owned(),
        When::Weekday { .. } => "weekday".to_owned(),
        When::Week { .. } => "week".to_owned(),
        When::Month { .. } => "month".to_owned(),
        When::Interval { minutes, .. } if *minutes < 60 => format!("{minutes}m"),
        When::Interval { minutes, .. } => format!("{}h", minutes / 60),
        When::Custom(_) => "custom".to_owned(),
    }
}

/// Each cadence reads as the start of a sentence, or stands alone.
fn every_label(v: &str) -> String {
    use i18n::local;
    if let Some(n) = v.strip_suffix('m').filter(|n| n.parse::<u32>().is_ok()) {
        return fill(
            local("Every {n} minutes", "Cada {n} minutos", "每 {n} 分钟"),
            &[("n", n)],
        );
    }
    if let Some(n) = v.strip_suffix('h').filter(|n| n.parse::<u32>().is_ok()) {
        if n == "1" {
            return tr("schedules.runs.hourly").to_owned();
        }
        return fill(
            local("Every {n} hours", "Cada {n} horas", "每 {n} 小时"),
            &[("n", n)],
        );
    }
    match v {
        "continuous" => local("Continuous", "Continuo", "连续"),
        "custom" => tr("schedules.every.custom"),
        "day" => local("Every day", "Cada día", "每天"),
        "weekday" => local("Weekdays", "De lunes a viernes", "工作日"),
        "week" => local("Weekly", "Cada semana", "每周"),
        "month" => local("Monthly", "Cada mes", "每月"),
        other => other,
    }
    .to_owned()
}

/// The time a shape keeps when the first picker changes, else 09:00.
fn at_of(w: &When) -> (u8, u8) {
    match w {
        When::Day { at }
        | When::Weekday { at }
        | When::Week { at, .. }
        | When::Month { at, .. } => *at,
        _ => (9, 0),
    }
}

/// The days a shape runs on.
fn days_of(w: &When) -> u8 {
    match w {
        When::Weekday { .. } => MON_FRI,
        When::Week { days, .. } | When::Interval { days, .. } => *days,
        _ => ALL_DAYS,
    }
}

/// `weekOf`: a week of Mon to Fri is a weekday schedule; every day is a day schedule.
fn week_of(days: u8, at: (u8, u8)) -> When {
    match days {
        MON_FRI => When::Weekday { at },
        ALL_DAYS => When::Day { at },
        days => When::Week { days, at },
    }
}

/// `withEvery`: the shape for a new first-picker value, keeping what carries over.
fn with_every(w: &When, value: &str) -> When {
    let at = at_of(w);
    let days = days_of(w);
    match value {
        "day" => When::Day { at },
        "weekday" => When::Weekday { at },
        "week" => When::Week {
            days: if days == ALL_DAYS { 1 << 1 } else { days },
            at,
        },
        "month" => When::Month { day: 1, at },
        "custom" => When::Custom(w.cron()),
        v => {
            let n: u32 = v[..v.len().saturating_sub(1)].parse().unwrap_or(5);
            When::Interval {
                minutes: if v.ends_with('h') { n * 60 } else { n },
                window: match w {
                    When::Interval { window, .. } => *window,
                    _ => None,
                },
                days,
            }
        }
    }
}

fn with_at(w: &When, at: (u8, u8)) -> When {
    match w {
        When::Day { .. } => When::Day { at },
        When::Weekday { .. } => When::Weekday { at },
        When::Week { days, .. } => When::Week { days: *days, at },
        When::Month { day, .. } => When::Month { day: *day, at },
        other => other.clone(),
    }
}

fn with_days(w: &When, days: u8) -> When {
    match w {
        When::Interval {
            minutes, window, ..
        } => When::Interval {
            minutes: *minutes,
            window: *window,
            days,
        },
        When::Day { at } | When::Weekday { at } | When::Week { at, .. } => week_of(days, *at),
        other => other.clone(),
    }
}

fn with_window(w: &When, window: Option<(u8, u8)>) -> When {
    match w {
        When::Interval { minutes, days, .. } => When::Interval {
            minutes: *minutes,
            window,
            days: *days,
        },
        other => other.clone(),
    }
}

pub(crate) fn run_progress(s: &Summary) -> String {
    let runs = tr("schedules.runs");
    let count = s.schedule.run_count;
    match s.schedule.max_runs {
        Some(max) => format!("{runs} {count}/{max}"),
        None => format!("{runs} {count}"),
    }
}

fn can_run(s: &Summary) -> bool {
    !s.open && s.schedule.paused_at.is_none() && s.schedule.stop_reason.is_none()
}

fn can_resume(s: &Summary) -> bool {
    s.open
        || s.schedule
            .max_runs
            .is_none_or(|max| s.schedule.run_count < max)
}

/// The rule of `skiff schedule` for a name.
fn name_ok(name: &str) -> bool {
    let mut c = name.chars();
    name.len() <= 60
        && c.next().is_some_and(|x| x.is_ascii_alphanumeric())
        && c.all(|x| x.is_ascii_alphanumeric() || matches!(x, '_' | '.' | '-'))
}

/// The target of a schedule that the page can change.
fn saved_target(s: &schedule::Schedule) -> Option<Target> {
    match s.target.as_deref() {
        Some("skipper") => Some(Target::Skipper(
            s.owner.clone().unwrap_or_else(|| "grand".to_owned()),
        )),
        Some("type") => Some(Target::Type {
            project: s.project.clone().unwrap_or_default(),
            kind: s.task_type.clone().unwrap_or_default(),
        }),
        _ => None,
    }
}

/// `targetProject`: the project whose letters lead the target.
fn target_project(s: &Summary) -> Option<&str> {
    if s.schedule.target.as_deref() == Some("skipper") {
        return s
            .schedule
            .owner
            .as_deref()
            .filter(|o| *o != "grand" && !o.starts_with("fleet:"));
    }
    s.schedule.project.as_deref()
}

impl Workspace {
    pub(crate) fn park_schedule(&mut self) -> Option<Option<String>> {
        let f = self.ledger.editor.form.take()?;
        let st = &mut self.ledger.editor;
        let uid = f.uid.clone();
        st.drafts.insert((st.socket.clone(), uid.clone()), f);
        self.inputs_clear("set.schedules.");
        Some(uid)
    }

    /// The page reads the schedules, and makes the fields of an open schedule's page.
    pub fn open_schedules(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.load_schedules(cx);
        if shown {
            self.schedule_fields();
        }
    }

    /// Capture the destination before queuing work. A missing remote
    /// connection must never select the local CLI or filesystem.
    fn schedule_source(&self) -> Option<Source> {
        if self.hosts.down {
            return None;
        }
        if !self.remote() {
            return Some(Source::Local(self.socket.clone()));
        }
        let c = self.ledger_connection()?;
        c.hello().require(&Capability::schedules()).ok()?;
        Some(Source::Host(c.clone()))
    }

    /// Reads the schedules again. A newer read wins.
    fn load_schedules(&mut self, cx: &mut Context<Self>) {
        let Some(source) = self.schedule_source() else {
            return;
        };
        let rt = self.rt.clone();
        let projects = self.projects.iter().map(|p| p.name.clone()).collect();
        self.ledger.editor.asked += 1;
        let mine = self.ledger.editor.asked;
        let all: Vec<SessionInfo> = self.screens.iter().map(|s| s.info.clone()).collect();
        self.bg(
            cx,
            move || match source {
                Source::Local(_) => read_all(&all),
                Source::Host(c) => rt.block_on(read_host(&c, projects)),
            },
            move |this, read: Read, cx| {
                let st = &mut this.ledger.editor;
                if mine != st.asked {
                    return;
                }
                st.tasks = read.tasks;
                st.projects = read.projects;
                st.clock24 = read.clock24;
                this.apply_schedule_list(read.list, cx);
            },
        );
    }

    /// Reconcile both the Ledger poll and explicit reads with the open editor.
    /// Polls update run state. Only opening the editor initializes the draft.
    pub(crate) fn apply_schedule_list(
        &mut self,
        list: Result<Vec<Summary>, String>,
        cx: &mut Context<Self>,
    ) {
        let st = &mut self.ledger.editor;
        let old_index = st
            .page()
            .flatten()
            .and_then(|id| st.list.iter().position(|s| s.schedule.uid == id));
        st.list = match list {
            Ok(list) => list,
            Err(e) => {
                st.read_error = Some(e);
                return;
            }
        };
        st.read_error = None;
        // Inputs belong to the window. A parked Host only updates its list.
        if self.hosts.background {
            return;
        }
        if let Some(uid) = st.page().flatten()
            && !st.list.iter().any(|s| s.schedule.uid == uid)
        {
            st.form = None;
            let next = old_index
                .and_then(|i| st.list.get(i).or_else(|| st.list.last()))
                .map(|s| format!("sc:{}", s.schedule.uid));
            self.inputs_clear("set.schedules.");
            if !self.mission.open && self.settings.is_none() && self.ledger_shown() {
                self.back_series();
                self.ledger.lit = next;
            }
            return;
        }
        self.refresh_schedule_preview(cx);
    }

    /// The fields of the open schedule's page, with the page's values.
    pub(crate) fn schedule_fields(&mut self) {
        let Some(f) = self.ledger.editor.form.as_ref() else {
            return;
        };
        if self.input_text(K_COUNT) == f.limits.count
            && self.input_text(K_NAME) == f.name
            && self.input_text(K_CRON) == f.cron
            && self.input_text(K_TEXT) == f.text
        {
            return;
        }
        let (name, line, text) = (f.name.clone(), f.cron.clone(), f.text.clone());
        let count = f.limits.count.clone();
        self.input_set(K_COUNT, &count, false);
        self.input_set(K_NAME, &name, false);
        self.input_set(K_CRON, &line, false);
        self.input_set(K_TEXT, &text, true);
    }

    /// Opens a schedule's page, or with `None` the page of a new one.
    pub(crate) fn open_schedule(&mut self, uid: Option<String>, cx: &mut Context<Self>) {
        if self.schedule_source().is_none() || self.ledger.editor.making() {
            return;
        }
        self.park_schedule();
        let owner = if self.settings.is_none() {
            self.ledger_filter()
        } else {
            None
        };
        let st = &mut self.ledger.editor;
        st.begin_controls();
        st.handles.borrow_mut().clear();
        st.socket = self.socket.clone();
        st.prompt_read += 1;
        let mut form = match &uid {
            None => Form {
                cron: "0 9 * * *".to_owned(),
                target: Some(Target::Skipper(owner.unwrap_or_else(|| "grand".to_owned()))),
                saved_text: Some(String::new()),
                ..Form::default()
            },
            Some(id) => {
                let Some(s) = st.list.iter().find(|s| &s.schedule.uid == id) else {
                    return;
                };
                Form {
                    uid: Some(id.clone()),
                    original: Some(s.schedule.clone()),
                    limits: Limits::from_schedule(&s.schedule),
                    name: s.schedule.name.clone(),
                    cron: s.schedule.cron.clone(),
                    target: saved_target(&s.schedule),
                    custom: When::from_cron(&s.schedule.cron).is_custom(),
                    // No prompt: there is no file to read.
                    saved_text: s.prompt.is_none().then(String::new),
                    ..Form::default()
                }
            }
        };
        if let Some(old) = st.drafts.remove(&(st.socket.clone(), uid.clone())) {
            form = old;
        }
        let unread = form.saved_text.is_none();
        st.form = Some(form);
        for key in [K_NAME, K_CRON, K_TEXT, K_COUNT] {
            self.input_drop(key);
        }
        self.schedule_fields();
        self.refresh_schedule_preview(cx);
        match uid {
            // A new schedule's page takes the keys in its name.
            None => self.input_focus = Some(K_NAME.to_owned()),
            Some(id) if unread => self.sched_load_task(id, cx),
            Some(_) => {}
        }
    }

    /// Reads the task of the open schedule. A task the person changed stays.
    fn sched_load_task(&mut self, uid: String, cx: &mut Context<Self>) {
        let Some(source) = self.schedule_source() else {
            return;
        };
        let rt = self.rt.clone();
        let id = uid.clone();
        self.ledger.editor.prompt_read += 1;
        let read_id = self.ledger.editor.prompt_read;
        self.bg(
            cx,
            move || match source {
                Source::Local(_) => read_task(&id),
                Source::Host(c) => rt
                    .block_on(data::skipper_file_read(&c, HostFileScope::Schedule(id)))
                    .map(|f| schedule::prompt_of(&f.text).unwrap_or_default())
                    .map_err(|e| e.to_string()),
            },
            move |this, read: Result<String, String>, _| {
                if this.ledger.editor.prompt_read != read_id
                    || (!this.hosts.background && this.input_focused(K_TEXT))
                {
                    return;
                }
                let Some(f) = this
                    .ledger
                    .editor
                    .form
                    .as_mut()
                    .filter(|f| f.uid.as_deref() == Some(uid.as_str()))
                else {
                    return;
                };
                match read {
                    Ok(text) => {
                        f.saved_text = Some(text.clone());
                        if !f.text_typed {
                            f.text = text.clone();
                            f.text_err = None;
                            if !this.hosts.background {
                                this.input_set(K_TEXT, &text, true);
                            }
                        }
                    }
                    Err(e) => f.text_err = Some(e),
                }
            },
        );
    }

    // ---- Calls ----

    /// Adds a call of `skiff schedule` to the queue.
    fn sched_queue(&mut self, job: Job, cx: &mut Context<Self>) {
        let Some(source) = self.schedule_source() else {
            return;
        };
        let st = &mut self.ledger.editor;
        st.queue.push_back((source, job));
        self.pump_schedules(cx);
    }

    /// Runs the next call when none runs.
    fn pump_schedules(&mut self, cx: &mut Context<Self>) {
        let (source, job) = {
            let st = &mut self.ledger.editor;
            if st.running {
                return;
            }
            let Some((source, job)) = st.queue.pop_front() else {
                return;
            };
            st.running = true;
            (source, job)
        };
        let (args, check): (Vec<String>, Option<String>) = match &job {
            Job::Act { uid, act } => (
                vec![act.word().to_owned(), uid.clone()],
                (*act == Do::RunNow).then(|| uid.clone()),
            ),
            Job::Save { args, .. } => (args.clone(), None),
        };
        let all: Vec<SessionInfo> = self.screens.iter().map(|s| s.info.clone()).collect();
        let no_folder = self.sched_no_folder();
        let rt = self.rt.clone();
        self.bg(
            cx,
            move || match source {
                Source::Host(c) => rt
                    .block_on(data::schedule_call(&c, args))
                    .map_err(|e| e.to_string()),
                Source::Local(socket) => {
                    if let Some(uid) = check {
                        check_run(&uid, &all, &no_folder)?;
                    }
                    call(&socket, &args)
                }
            },
            move |this, result: Result<(), String>, cx| this.sched_job_done(job, result, cx),
        );
    }

    /// A call ended: its line shows where the change was made, and the list is read again.
    fn sched_job_done(&mut self, job: Job, result: Result<(), String>, cx: &mut Context<Self>) {
        let st = &mut self.ledger.editor;
        st.running = false;

        match job {
            Job::Act { uid, act } => {
                st.acting.retain(|u| *u != uid);
                if act == Do::Rm && result.is_ok() {
                    st.drafts.remove(&(st.socket.clone(), Some(uid.clone())));
                }
                st.failed_uid = Some(uid);
                st.error = result.err();
            }
            Job::Save { uid, .. } => {
                let active = st.form.as_ref().is_some_and(|f| f.uid == uid);
                let key = (st.socket.clone(), uid);
                let form = if active {
                    st.form.as_mut()
                } else {
                    st.drafts.get_mut(&key)
                };
                if let Some(f) = form {
                    f.making = false;
                    f.save_error = result.err();
                    if f.save_error.is_none() {
                        if active && !self.hosts.background {
                            self.dismiss_schedule_sheet(cx);
                        } else if active {
                            st.form = None;
                        } else {
                            st.drafts.remove(&key);
                        }
                    }
                }
            }
        }
        self.refresh_schedule_runs();
        self.load_schedules(cx);
        self.pump_schedules(cx);
    }

    /// Run now, Pause, Resume or Delete. One call runs for a schedule at a time.
    fn schedule_act(&mut self, uid: &str, act: Do, cx: &mut Context<Self>) {
        if self.schedule_source().is_none() {
            return;
        }
        let st = &mut self.ledger.editor;
        if st.acting.iter().any(|u| u == uid) {
            return;
        }
        if !st.list.iter().any(|s| {
            s.schedule.uid == uid
                && match act {
                    Do::RunNow => can_run(s),
                    Do::Resume => can_resume(s),
                    _ => true,
                }
        }) {
            return;
        }
        st.socket = self.socket.clone();
        st.error = None;
        st.failed_uid = None;
        st.acting.push(uid.to_owned());
        self.sched_queue(
            Job::Act {
                uid: uid.to_owned(),
                act,
            },
            cx,
        );
    }

    /// −: asks first.
    fn sched_ask_delete(&mut self, uid: &str) {
        let Some(name) = self
            .ledger
            .editor
            .list
            .iter()
            .find(|s| s.schedule.uid == uid)
            .map(|s| s.schedule.name.clone())
        else {
            return;
        };
        self.confirm = Some(Confirm {
            title: fill(tr("schedules.deleteTitle"), &[("name", &name)]),
            body: tr("schedules.deleteBody").to_owned(),
            action: tr("schedules.delete").to_owned(),
            act: Act::Pick("set.schedules.rm".to_owned(), uid.to_owned()),
        });
    }

    // ---- Who gets the task ----

    /// The projects whose folder is gone.
    fn sched_no_folder(&self) -> Vec<String> {
        self.projects
            .iter()
            .filter(|p| {
                matches!(
                    p.error_kind,
                    Some(ProjectError::Missing | ProjectError::NotFolder)
                )
            })
            .map(|p| p.name.clone())
            .collect()
    }

    /// `targetFaults` with the lists on the page.
    fn sched_faults(&self, x: &Target) -> Vec<(String, bool)> {
        let st = &self.ledger.editor;
        target_faults(
            x,
            st.projects.as_deref(),
            st.tasks.as_deref(),
            None,
            &self.sched_no_folder(),
        )
    }

    /// `skipperChoices`: the Skiff agent, each fleet's Skipper, then the Skipper
    /// of each project in no fleet, as (owner key, `--skipper` value, name).
    fn sched_skippers(&self) -> Vec<(String, String, String)> {
        let mut fleets: Vec<&str> = Vec::new();
        for p in &self.projects {
            if let Some(f) = p.fleet.as_deref()
                && !fleets.contains(&f)
            {
                fleets.push(f);
            }
        }
        let mut out = vec![(
            "grand".to_owned(),
            "grand".to_owned(),
            self.main_name.clone(),
        )];
        for f in &fleets {
            out.push((
                format!("fleet:{f}"),
                format!("fleet:{f}"),
                format!("{f} {}", self.skipper_word),
            ));
        }
        for p in self
            .projects
            .iter()
            .filter(|p| p.fleet.is_none() && !p.closed)
        {
            // A project that shares a fleet's name needs the prefix.
            let arg = if fleets.contains(&p.name.as_str()) {
                format!("project:{}", p.name)
            } else {
                p.name.clone()
            };
            out.push((
                p.name.clone(),
                arg,
                format!("{} {}", p.name, self.skipper_word),
            ));
        }
        out
    }

    /// A Skipper by its owner key, as its session is named.
    pub(crate) fn sched_skipper_name(&self, owner: &str) -> String {
        if owner == "grand" {
            return self.main_name.clone();
        }
        let who = owner.strip_prefix("fleet:").unwrap_or(owner);
        format!("{who} {}", self.skipper_word)
    }

    fn sched_target_flags(&self, x: &Target) -> Vec<String> {
        match x {
            Target::Type { kind, .. } => {
                vec!["--to".into(), "type".into(), format!("--type={kind}")]
            }
            Target::Skipper(owner) => {
                let arg = self
                    .sched_skippers()
                    .into_iter()
                    .find(|c| c.0 == *owner)
                    .map_or_else(|| owner.clone(), |c| c.1);
                vec!["--to".into(), "skipper".into(), "--skipper".into(), arg]
            }
        }
    }

    fn sched_pick_target(&mut self, next: Target, _cx: &mut Context<Self>) {
        let st = &self.ledger.editor;
        let Some(f) = &st.form else { return };
        let saved = f
            .uid
            .as_ref()
            .and_then(|u| st.list.iter().find(|s| &s.schedule.uid == u));
        let fixed = f.goal().is_some() || saved.is_some_and(|s| s.schedule.command.is_some());
        let next = match (next, saved) {
            (Target::Type { kind, .. }, Some(s)) if fixed => Target::Type {
                project: s.schedule.project.clone().unwrap_or_default(),
                kind,
            },
            (x, _) => x,
        };
        if let Some(f) = self.ledger.editor.form.as_mut() {
            f.target = Some(next);
            f.save_error = None;
        }
    }

    /// The other kind of target, with its last picks.
    fn sched_change_kind(&mut self, to_type: bool, cx: &mut Context<Self>) {
        let st = &mut self.ledger.editor;
        let saved = st
            .form
            .as_ref()
            .and_then(|f| f.original.as_ref())
            .and_then(saved_target);
        let Some(f) = st.form.as_mut() else { return };
        let Some(now) = f.target.clone() else { return };
        if matches!(now, Target::Type { .. }) == to_type {
            return;
        }
        match now {
            Target::Skipper(_) => f.kept_skipper = Some(now),
            Target::Type { .. } => f.kept_type = Some(now),
        }
        let kept = if to_type {
            f.kept_type.clone()
        } else {
            f.kept_skipper.clone()
        };
        let next = kept
            .or_else(|| saved.filter(|x| matches!(x, Target::Type { .. }) == to_type))
            .unwrap_or_else(|| {
                if to_type {
                    Target::Type {
                        project: String::new(),
                        kind: String::new(),
                    }
                } else {
                    Target::Skipper("grand".to_owned())
                }
            });
        self.sched_pick_target(next, cx);
    }

    /// Keep the advanced field in sync with the pickers.
    fn sched_put_when(&mut self, next: When, cx: &mut Context<Self>) {
        let st = &mut self.ledger.editor;
        let Some(f) = st.form.as_mut() else { return };
        f.custom = next.is_custom();
        f.cron = next.cron();
        let line = f.cron.clone();
        f.save_error = None;
        self.input_put(K_CRON, &line);
        self.refresh_schedule_preview(cx);
        cx.notify();
    }

    /// A pick in a picker of the schedule's page, and the answer of the delete dialog.
    pub fn pick_schedules(&mut self, key: &str, value: &str, cx: &mut Context<Self>) {
        if self.schedule_source().is_none() || self.ledger.editor.making() {
            return;
        }
        let Some(what) = key.strip_prefix("set.schedules.") else {
            return;
        };
        match what {
            "edit" => return self.show_series(Some(value.to_owned()), cx),
            "delete" => return self.sched_ask_delete(value),
            "run-now" => return self.schedule_act(value, Do::RunNow, cx),
            "pause" => return self.schedule_act(value, Do::Pause, cx),
            "resume" => return self.schedule_act(value, Do::Resume, cx),
            "rm" => return self.schedule_act(value, Do::Rm, cx),
            "kind" => return self.sched_change_kind(value == "type", cx),
            "owner" => return self.sched_pick_target(Target::Skipper(value.to_owned()), cx),
            "project" | "type" => {
                let Some(Target::Type { project, kind }) = self
                    .ledger
                    .editor
                    .form
                    .as_ref()
                    .and_then(|f| f.target.clone())
                else {
                    return;
                };
                let next = if what == "project" {
                    Target::Type {
                        project: value.to_owned(),
                        kind,
                    }
                } else {
                    Target::Type {
                        project,
                        kind: value.to_owned(),
                    }
                };
                return self.sched_pick_target(next, cx);
            }
            _ => {}
        }
        let st = &mut self.ledger.editor;
        let Some(f) = st.form.as_mut() else { return };
        let w = f.when();
        let n: u8 = value.parse().unwrap_or(0);
        let window = match &w {
            When::Interval { window, .. } => *window,
            _ => None,
        };
        let next: Option<When> = match what {
            "every" if value == "continuous" => {
                if cron::Cron::parse(&f.cron).is_err() {
                    f.save_error = Some(
                        i18n::local(
                            "Invalid cron expression.",
                            "Expresión cron no válida.",
                            "cron 表达式无效。",
                        )
                        .into(),
                    );
                    cx.notify();
                    return;
                }
                if f.goal().is_none() {
                    let completed = st
                        .list
                        .iter()
                        .find(|s| Some(&s.schedule.uid) == f.uid.as_ref())
                        .map_or(0, |s| s.schedule.run_count);
                    if f.limits
                        .count
                        .trim()
                        .parse::<i64>()
                        .ok()
                        .is_none_or(|n| n <= completed)
                    {
                        f.limits.count = completed.saturating_add(10).to_string();
                    }
                } else if f
                    .goal()
                    .is_some_and(|s| !s.continuous && s.max_runs.is_none())
                {
                    return;
                }
                f.limits.continuous = true;
                f.save_error = None;
                let count = f.limits.count.clone();
                self.input_put(K_COUNT, &count);
                cx.notify();
                return;
            }
            "every" => {
                f.editing_days = value == "week";
                f.limits.continuous = false;
                Some(if value == every(&w) {
                    w.clone()
                } else {
                    with_every(&w, value)
                })
            }
            "days" => {
                f.editing_days = true;
                let now = days_of(&w);
                let picked = match value {
                    "monfri" => MON_FRI,
                    "all" => ALL_DAYS,
                    v => now ^ (1u8 << v.trim_start_matches('t').parse::<u8>().unwrap_or(0).min(6)),
                };
                // A week keeps one day at least.
                let days = if picked == 0 { now } else { picked };
                (days != now).then(|| with_days(&w, days))
            }
            "day" => match &w {
                When::Month { at, .. } if (1..=28).contains(&n) => {
                    Some(When::Month { day: n, at: *at })
                }
                _ => None,
            },
            "window" | "from" if value == "all" => Some(with_window(&w, None)),
            "window" => Some(with_window(&w, Some((n.min(23), (n.min(23) + 9).min(24))))),
            "from" => window
                .filter(|(_, z)| n < *z)
                .map(|(_, z)| with_window(&w, Some((n, z)))),
            "to" => window
                .filter(|(a, _)| n > *a && n <= 24)
                .map(|(a, _)| with_window(&w, Some((a, n)))),
            _ => None,
        };
        if let Some(next) = next {
            self.sched_put_when(next, cx);
        }
    }

    /// Kit sends changes while typing and again on blur. Neither writes to the Host.
    pub fn commit_schedules(&mut self, key: &str, text: &str, cx: &mut Context<Self>) {
        if self.socket != self.ledger.editor.socket {
            return;
        }
        let Some(f) = self.ledger.editor.form.as_mut() else {
            return;
        };
        if f.making {
            return;
        }
        match key {
            K_NAME => f.name = text.to_owned(),
            K_CRON => f.cron = text.to_owned(),
            K_COUNT => f.limits.count = text.to_owned(),
            K_TEXT => {
                f.text = text.to_owned();
                f.text_typed = f.saved_text.as_deref() != Some(text);
            }
            _ => return,
        }
        f.save_error = None;
        if key == K_CRON {
            self.refresh_schedule_preview(cx);
        }
    }

    /// The count on the page's tab.
    pub fn count_schedules(&self) -> String {
        self.ledger.editor.list.len().to_string()
    }

    // ---- The list ----

    /// `.lg-tag`: a project's letters in its color.
    fn schedule_tag(&self, project: Option<&str>) -> Option<AnyElement> {
        let p = self
            .projects
            .iter()
            .find(|p| Some(p.name.as_str()) == project)?;
        let pc = self.project_color(Some(p));
        Some(
            div()
                .size(px(14.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .bg(rgba_of(pc, 0.14))
                .font_family("JetBrains Mono")
                .font_weight(FontWeight::BOLD)
                .text_size(px(8.))
                .text_color(rgb(pc))
                .child(p.short.clone())
                .into_any_element(),
        )
    }

    /// `targetText`: `type fix`, `pane brief`, the Skipper's name, `command`.
    fn sched_target_text(&self, s: &Summary) -> String {
        match s.schedule.target.as_deref() {
            Some("type") => format!(
                "{} {}",
                tr("tasks.type"),
                s.schedule.task_type.as_deref().unwrap_or_default()
            ),
            Some("pane") => format!(
                "{} {}",
                tr("disk.why.pane"),
                s.schedule.pane.as_deref().unwrap_or_default()
            ),
            Some("skipper") => {
                self.sched_skipper_name(s.schedule.owner.as_deref().unwrap_or("grand"))
            }
            _ if s.schedule.command.is_some() => tr("schedules.targetCommand").to_owned(),
            _ => tr("schedules.nothing").to_owned(),
        }
    }

    /// A button of a row or of the page's head. `on`: it can be pressed.
    fn schedule_btn(
        &self,
        id: String,
        word: &str,
        kind: Btn,
        on: bool,
        cx: &Context<Self>,
        run: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        self.schedule_button(id, word, kind, on, cx, run)
            .into_any_element()
    }

    fn schedule_button(
        &self,
        id: String,
        word: &str,
        kind: Btn,
        on: bool,
        cx: &Context<Self>,
        run: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Button {
        let route = self.hosts.generation;
        let draft = self.ledger.editor.prompt_read;
        let control = (on && self.settings.is_none()).then(|| self.ledger.editor.control(&id, cx));
        let lit = control
            .as_ref()
            .is_some_and(|(stop, _)| self.stop_on(*stop));
        let run = on.then(|| {
            Self::press(cx, move |this, _, _, cx| {
                if this.hosts.generation == route
                    && this.ledger.editor.prompt_read == draft
                    && !this.ledger.editor.making()
                {
                    run(this, cx);
                    cx.notify();
                }
            })
        });
        self.set_btn(id, word, kind, run, cx)
            .when_some(control, |d, (stop, handle)| {
                d.track_focus(&handle)
                    .map(|d| self.schedule_pointer(d, stop, cx))
                    .map(|d| self.schedule_keys(d, cx))
            })
            .when(self.settings.is_none() && self.ledger_width() < 310., |d| {
                d.px(px(6.))
            })
            .when(lit, |d| d.border_1().border_color(rgb(self.tokens.text_3)))
    }

    /// Run now, and Pause or Resume, for a schedule.
    fn schedule_acts(&self, s: &Summary, st: &State, cx: &Context<Self>) -> Vec<AnyElement> {
        let uid = s.schedule.uid.clone();
        let busy = st.making() || st.acting.iter().any(|u| *u == uid);
        let paused = s.schedule.paused_at.is_some();
        let (run, pause) = (uid.clone(), uid.clone());
        vec![
            self.schedule_btn(
                format!("sched-run:{uid}"),
                tr("schedules.runNow"),
                Btn::Std,
                can_run(s) && !busy,
                cx,
                move |this, cx| this.schedule_act(&run, Do::RunNow, cx),
            ),
            self.schedule_btn(
                format!("sched-pause:{uid}"),
                if paused {
                    tr("schedules.resume")
                } else {
                    tr("schedules.pause")
                },
                Btn::Std,
                !busy && (!paused || can_resume(s)),
                cx,
                move |this, cx| {
                    this.schedule_act(&pause, if paused { Do::Resume } else { Do::Pause }, cx)
                },
            ),
        ]
    }

    /// One schedule: its mark, name, when, target, next run, last run and buttons.
    fn schedule_row(&self, s: &Summary, st: &State, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let uid = s.schedule.uid.clone();
        let paused = s.schedule.paused_at.is_some();
        let lead = div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(div().size(px(8.)).flex_none().bg(rgb(if paused {
                t.rule_strong
            } else {
                t.ok
            })))
            .into_any_element();
        let name = div()
            .px(px(12.))
            .truncate()
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .when(paused, |d| d.text_color(rgb(t.text_dim)))
            .child(s.schedule.name.clone())
            .into_any_element();
        let cadence = if s.schedule.continuous {
            i18n::local("Continuous", "Continuo", "连续").to_owned()
        } else {
            when_words(&s.schedule.cron, &s.when, st.clock24)
        };
        let words = div()
            .size_full()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(12.))
            .text_size(px(12.))
            .text_color(rgb(if paused { t.text_dim } else { t.text_2 }))
            .child(div().min_w_0().truncate().child(cadence))
            .when(s.custom && !s.schedule.continuous, |d| {
                d.child(
                    div()
                        .flex_none()
                        .font_family("JetBrains Mono")
                        .text_size(px(12.))
                        .text_color(rgb(t.text_3))
                        .child(s.schedule.cron.clone()),
                )
            })
            .into_any_element();
        let target = div()
            .size_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .text_size(px(12.))
            .text_color(rgb(if paused { t.text_dim } else { t.text_2 }))
            .children(self.schedule_tag(target_project(s)))
            .child(div().min_w_0().truncate().child(self.sched_target_text(s)))
            .into_any_element();
        // The next run in local time. An older ledger's own text otherwise.
        let next = match &s.next {
            None if s.schedule.paused_at.is_none() => "—".to_owned(),
            None => tr("schedules.paused").to_owned(),
            Some(own) => s
                .schedule
                .next_at
                .as_deref()
                .and_then(|at| date_time(at, st.clock24))
                .unwrap_or_else(|| own.clone()),
        };
        let last = match s.last {
            None => self.cell_none(),
            Some(word) => {
                let dot = div().size(px(7.)).flex_none().rounded(px(3.5));
                let dot = match word {
                    "succeeded" => dot.bg(rgb(t.done)),
                    "running" => dot.bg(rgb(t.working)),
                    "failed" => dot.bg(rgb(t.error)),
                    _ => dot.border_1().border_color(rgb(t.text_dim)),
                };
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .text_size(px(12.))
                    .child(dot)
                    .child(div().min_w_0().truncate().child(match word {
                        "succeeded" => tr("schedules.last.succeeded"),
                        "failed" => tr("schedules.last.failed"),
                        "running" => tr("schedules.last.running"),
                        "pending" => tr("schedules.last.pending"),
                        "skipped" => tr("schedules.last.skipped"),
                        other => other,
                    }))
                    .into_any_element()
            }
        };
        let end = {
            let route = self.hosts.generation;
            let (edit, remove) = (uid.clone(), uid.clone());
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(8.))
                .px(px(12.))
                .children(self.schedule_acts(s, st, cx))
                .child(self.set_btn(
                    format!("sched-edit:{uid}"),
                    tr("schedules.edit"),
                    Btn::Std,
                    Some(Self::press(cx, move |this, _, window, cx| {
                        if this.hosts.generation == route {
                            this.edit_series(edit.clone(), window, cx);
                            cx.notify();
                        }
                    })),
                    cx,
                ))
                .child(
                    // − deletes the schedule. It asks first.
                    self.glyph_btn(
                        format!("sched-rm:{uid}"),
                        "−",
                        tr("schedules.delete"),
                        Some(Self::press(cx, move |this, _, _, cx| {
                            if this.hosts.generation != route {
                                return;
                            }
                            this.sched_ask_delete(&remove);
                            cx.notify();
                        })),
                        true,
                        cx,
                    ),
                )
                .into_any_element()
        };
        self.set_row(
            &COLS,
            vec![lead, name, words, target, self.cell_mono(next), last, end],
        )
        .into_any_element()
    }

    // ---- The page of one schedule ----

    /// Record the last control in the scrollable Ledger or Mission editor.
    fn sheet_marker(&self) -> Option<AnyElement> {
        if self.settings.is_some() {
            return None;
        }
        let st = &self.ledger.editor;
        let stop = st.controls.borrow().last()?.0;
        let bounds = Rc::new(Cell::new(Bounds::default()));
        st.sheet_bounds.borrow_mut().push((stop, bounds.clone()));
        Some(
            gpui::canvas(move |at, _, _| bounds.set(at), |_, _, _, _| {})
                .absolute()
                .size_full()
                .into_any_element(),
        )
    }

    /// Inline Select with the same options and Host routing as Settings.
    fn schedule_pk(
        &self,
        id: &str,
        title: &'static str,
        shows: String,
        choices: Vec<Choice>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let face = (id == "owner")
            .then(|| choices.iter().find(|c| c.on))
            .flatten()
            .map(|c| self.face((c.value != "grand").then_some(c.value.as_str()), 20.));
        let st = &self.ledger.editor;
        let id = format!("sched-pk:{id}:{}", st.prompt_read);
        let enabled = !st.making() && !choices.is_empty();
        let options = if enabled {
            choices
                .into_iter()
                .map(|choice| SelectOption {
                    key: choice.key.to_owned(),
                    value: choice.value,
                    label: choice.label,
                    selected: choice.on,
                    disabled: choice.off,
                })
                .collect()
        } else {
            Vec::new()
        };
        let stop = (enabled && self.settings.is_none()).then(|| st.control(&id, cx).0);
        let face = div()
            .id("schedule-value")
            .relative()
            .flex()
            .items_center()
            .when_some(stop, |d, stop| {
                d.when(self.stop_on(stop), |d| {
                    d.border_1().border_color(rgb(t.text_3))
                })
                .children(self.sheet_marker())
                .map(|d| self.schedule_pointer(d, stop, cx))
            })
            .min_h(px(28.))
            .max_w_full()
            .flex_none()
            .gap(px(5.))
            .px(px(10.))
            .rounded(px(6.))
            .bg(t.btn_fill())
            .text_size(px(14.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(t.text))
            .whitespace_nowrap()
            .when(enabled, |d| d.hover(|s| s.bg(rgba_of(t.text, 0.14))))
            .children(face)
            .child(div().min_w_0().truncate().child(shows.clone()))
            .child(
                svg()
                    .path(icons::path("pick"))
                    .w(px(8.))
                    .h(px(4.))
                    .flex_none()
                    .text_color(rgb(t.text_dim)),
            )
            .into_any_element();
        self.select_picker(id, title, &shows, options, face, false, cx)
    }

    /// `.sent`: the words and pickers of a sentence, on one line that can wrap.
    fn schedule_sentence(&self, parts: Vec<AnyElement>) -> AnyElement {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .text_size(px(14.))
            .text_color(rgb(self.tokens.text_2))
            .children(parts)
            .into_any_element()
    }

    /// `whenSentence`: the When sentence, as pickers.
    fn sched_when_sentence(
        &self,
        f: &Form,
        c24: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let w = f.when();
        let now = if f.limits.continuous {
            "continuous".into()
        } else if f.editing_days && matches!(w, When::Day { .. } | When::Weekday { .. }) {
            "week".into()
        } else {
            every(&w)
        };
        let word = |text: &str| div().flex_none().child(text.to_owned()).into_any_element();
        let first: Vec<Choice> = ["day", "weekday", "week", "month"]
            .iter()
            .map(|v| (*v).to_owned())
            .chain(
                f.goal()
                    .is_none_or(|s| s.continuous || s.max_runs.is_some())
                    .then(|| "continuous".to_owned()),
            )
            .chain([5, 10, 15, 20, 30].iter().map(|m| format!("{m}m")))
            .chain([1, 2, 3, 4, 6, 8, 12].iter().map(|h| format!("{h}h")))
            .chain(["custom".to_owned()])
            .map(|v| {
                let (label, on) = (every_label(&v), v == now);
                choice("set.schedules.every", v, label, on)
            })
            .collect();
        let first = self.schedule_pk("every", tr("schedules.when"), every_label(&now), first, cx);
        if f.limits.continuous {
            return self.schedule_sentence(vec![first]);
        }
        let time = |at| self.schedule_clock(at, c24, cx);
        let mut parts = Vec::new();
        match &w {
            When::Custom(_) => {
                if !f.making && self.settings.is_none() {
                    self.ledger.editor.stop(Stop::Field(K_CRON));
                }
                let focused = self.input_focused(K_CRON);
                let look = Look {
                    mono: true,
                    size: 13.,
                    medium: false,
                };
                parts.push(first);

                parts.push(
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
                        .when(!f.making, |d| {
                            d.children(self.sheet_marker()).child(self.stop(
                                K_CRON,
                                Kind::Field,
                                0.,
                                6.,
                                cx,
                            ))
                        })
                        .child(self.input_el(K_CRON, look, t.text, "", window, cx))
                        .into_any_element(),
                );
            }
            When::Day { at } | When::Weekday { at } | When::Week { at, .. } => {
                parts.extend([first, word(tr("schedules.at")), time(*at)]);
            }
            When::Month { day, at } => {
                let day_pk = self.schedule_pk(
                    "day",
                    tr("schedules.dayOfMonth"),
                    day.to_string(),
                    (1..=28u8)
                        .map(|n| {
                            choice("set.schedules.day", n.to_string(), n.to_string(), n == *day)
                        })
                        .collect(),
                    cx,
                );
                parts.extend([
                    first,
                    word(tr("schedules.onDay")),
                    day_pk,
                    word(tr("schedules.at")),
                    time(*at),
                ]);
            }
            When::Interval { window: hours, .. } => {
                parts.push(first);
                let all = choice(
                    "set.schedules.window",
                    "all",
                    tr("schedules.allDay"),
                    hours.is_none(),
                );
                match hours {
                    None => {
                        let mut list = vec![all];
                        list.extend((0..24u8).map(|n| {
                            choice(
                                "set.schedules.window",
                                n.to_string(),
                                i18n::arg("schedules.fromHour", "at", &hhmm((n, 0), c24)),
                                false,
                            )
                        }));
                        parts.push(self.schedule_pk(
                            "window",
                            tr("schedules.window"),
                            tr("schedules.allDay").to_owned(),
                            list,
                            cx,
                        ));
                    }
                    Some((a, z)) => {
                        let (a, z) = (*a, *z);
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
                            .map(|n| {
                                choice("set.schedules.to", n.to_string(), hhmm((n, 0), c24), n == z)
                            })
                            .collect();
                        parts.extend([
                            word(tr("schedules.from")),
                            self.schedule_pk(
                                "from",
                                tr("schedules.from"),
                                hhmm((a, 0), c24),
                                from,
                                cx,
                            ),
                            word(tr("schedules.to")),
                            self.schedule_pk("to", tr("schedules.to"), hhmm((z, 0), c24), to, cx),
                        ]);
                    }
                }
                if !f.editing_days && days_of(&w) == ALL_DAYS {
                    parts.push(
                        self.schedule_button(
                            "sched-days".into(),
                            i18n::local("Days…", "Días…", "星期…"),
                            Btn::Std,
                            !f.making,
                            cx,
                            |this, _| {
                                if let Some(form) = &mut this.ledger.editor.form {
                                    form.editing_days = true;
                                }
                            },
                        )
                        .when(!f.making, |d| d.children(self.sheet_marker()))
                        .into_any_element(),
                    );
                }
            }
        }
        self.schedule_sentence(parts)
    }

    /// `forSentence`: Skipper or Fresh pane, then the pickers of that kind.
    /// A command or an existing goal pins the project.
    /// `fresh`: the schedule can go to a fresh pane.
    fn sched_for_sentence(
        &self,
        now: &Target,
        st: &State,
        fixed: bool,
        fresh: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let is_type = matches!(now, Target::Type { .. });
        let mut kinds = vec![
            choice("set.schedules.kind", "skipper", "Skipper", !is_type),
            choice(
                "set.schedules.kind",
                "type",
                tr("schedules.freshPane"),
                is_type,
            ),
        ];
        kinds[1].off = !fresh && !is_type;
        let mut parts = vec![
            self.schedule_pk(
                "kind",
                tr("schedules.for"),
                if is_type {
                    tr("schedules.freshPane")
                } else {
                    "Skipper"
                }
                .to_owned(),
                kinds,
                cx,
            ),
        ];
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
        let or_none = |mut list: Vec<Choice>, key: &'static str, none: &str| {
            if list.is_empty() {
                let mut c = choice(key, "", none, false);
                c.off = true;
                list.push(c);
            }
            list
        };
        match now {
            Target::Skipper(owner) => {
                let all = self.sched_skippers();
                let shows = all
                    .iter()
                    .find(|c| c.0 == *owner)
                    .map_or_else(|| self.sched_skipper_name(owner), |c| c.2.clone());
                let list = all
                    .into_iter()
                    .map(|c| {
                        let on = c.0 == *owner;
                        choice("set.schedules.owner", c.0, c.2, on)
                    })
                    .collect();
                parts.push(self.schedule_pk("owner", "Skipper", shows, list, cx));
            }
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

    /// `.sp-label`: the name of a part of the page.
    fn schedule_label(&self, text: &str) -> AnyElement {
        div()
            .mt(px(16.))
            .mb(px(6.))
            .flex_none()
            .text_size(px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(self.tokens.text_3))
            .child(text.to_owned())
            .into_any_element()
    }

    /// `.sc-err`: the line of a change that failed, under its field.
    fn schedule_err(&self, text: &str) -> AnyElement {
        div()
            .pt(px(6.))
            .flex_none()
            .text_size(px(12.))
            .text_color(rgb(self.tokens.error_text))
            .child(text.to_owned())
            .into_any_element()
    }

    /// `.sp-note`: a quiet line under a part.
    fn schedule_note(&self, text: String) -> AnyElement {
        div()
            .pt(px(6.))
            .flex_none()
            .text_size(px(12.))
            .text_color(rgb(self.tokens.text_3))
            .child(text)
            .into_any_element()
    }

    /// List menus include Edit and the actions shown in the page bar.
    pub(crate) fn schedule_menu(&mut self, uid: &str, at: Point<Pixels>, all: bool) {
        let st = &self.ledger.editor;
        let Some(s) = st.list.iter().find(|s| s.schedule.uid == uid) else {
            return;
        };
        let busy = st.acting.iter().any(|u| u == uid);
        let mut choices = Vec::new();
        if all {
            let mut run = choice("set.schedules.run-now", uid, tr("schedules.runNow"), false);
            run.off = busy || !can_run(s);
            choices.push(run);
            let mut pause = if s.schedule.paused_at.is_some() {
                choice("set.schedules.resume", uid, tr("schedules.resume"), false)
            } else {
                choice("set.schedules.pause", uid, tr("schedules.pause"), false)
            };
            pause.off = busy || (s.schedule.paused_at.is_some() && !can_resume(s));
            choices.push(pause);
        }
        if st.page().is_none() {
            choices.push(choice(
                "set.schedules.edit",
                uid,
                tr("schedules.editDots"),
                false,
            ));
            self.ledger.lit = Some(format!("sc:{uid}"));
        }
        self.keys = crate::Keys::Ledger;
        let mut menu = menu_of(&s.schedule.name, &choices, at, self.project_color(None));
        if !choices.is_empty() {
            menu.entries.push(Entry::Sep);
        }
        menu.entries.push(Entry::Item(Item {
            icon: None,
            glyph: false,
            flip: false,
            label: tr("schedules.deleteDots").to_owned(),
            hint: String::new(),
            key: None,
            danger: true,
            disabled: busy,
            act: Act::Pick("set.schedules.delete".to_owned(), uid.to_owned()),
        }));
        self.ctx = Some(menu);
    }

    pub(crate) fn schedule_bar(&self, cx: &Context<Self>) -> AnyElement {
        let st = &self.ledger.editor;
        let Some(f) = &st.form else {
            return div().into_any_element();
        };
        let s = f
            .uid
            .as_ref()
            .and_then(|u| st.list.iter().find(|s| &s.schedule.uid == u));
        let panel = self.settings.is_none();
        // These actions apply to the saved schedule.
        let mut acts = Vec::new();
        if !panel {
            acts.push(self.schedule_btn(
                "sched-back".to_owned(),
                tr("schedules.back"),
                Btn::Std,
                !f.making,
                cx,
                |this, _| {
                    this.park_schedule();
                },
            ));
        }
        match s {
            Some(s) => acts.extend(self.schedule_acts(s, st, cx)),
            None => {}
        }
        if !panel {
            return self.set_head(tr("settings.tab.schedules"), acts, cx);
        }
        if let Some(s) = s {
            let uid = s.schedule.uid.clone();
            let more = st.handle("lg-more", cx);
            if !f.making {
                st.controls
                    .borrow_mut()
                    .push((Stop::More, Some(more.clone())));
            }
            let route = self.hosts.generation;
            acts.push(
                self.icon_btn(
                    format!("lg-more:{uid}"),
                    "more",
                    tr("gpui.scheduleMenu"),
                    16.,
                    (24., 24.),
                )
                .focusable(true)
                .track_focus(&more)
                .when(!f.making, |d| self.schedule_pointer(d, Stop::More, cx))
                .disabled(f.making)
                .when(self.stop_on(Stop::More), |d| {
                    d.border_1().border_color(rgb(self.tokens.text_3))
                })
                .on_click(cx.listener(move |this, e: &gpui::ClickEvent, _, cx| {
                    cx.stop_propagation();
                    if this.hosts.generation == route && !this.ledger.editor.making() {
                        this.schedule_menu(&uid, e.position(), false);
                    }
                    cx.notify();
                }))
                .into_any_element(),
            );
        }
        let route = self.hosts.generation;
        let back_handle = st.handle("lg-back", cx);
        let back = Button::new("lg-back")
            .track_focus(&back_handle)
            .accessibility_label(tr("schedules.back"))
            .disabled(f.making)
            .line_height(phi())
            .h(px(28.))
            .px(px(6.))
            .rounded(px(6.))
            .text_size(px(12.))
            .text_color(rgb(self.tokens.text_3))
            .child(if self.ledger_width() < 310. {
                i18n::local("‹ Back", "‹ Atrás", "‹ 返回").to_owned()
            } else {
                format!("‹   {}", tr("ledger.tabSchedules"))
            })
            .when(self.stop_on(Stop::Back), |d| {
                d.border_1().border_color(rgb(self.tokens.text_3))
            })
            .when(!f.making, |d| d.cursor_pointer())
            .hover(|s| s.bg(self.tokens.hover()))
            .when(!f.making, |d| self.schedule_pointer(d, Stop::Back, cx))
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.hosts.generation == route && !this.ledger.editor.making() {
                    this.back_series();
                    cx.notify();
                }
            }));
        div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .px(px(8.))
            .map(|d| self.schedule_keys(d, cx))
            .on_key_down(|event, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                }
            })
            .child(back)
            .child(div().flex().items_center().gap(px(6.)).children(acts))
            .into_any_element()
    }

    pub(crate) fn schedule_body(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let st = &self.ledger.editor;
        let Some(f) = &st.form else {
            return div().into_any_element();
        };
        let t = self.tokens;
        let s = f
            .uid
            .as_ref()
            .and_then(|u| st.list.iter().find(|s| &s.schedule.uid == u));
        let mut body = Vec::new();

        // The name.
        if !f.making && self.settings.is_none() {
            st.stop(Stop::Field(K_NAME));
        }
        if self.mission.open {
            body.push(self.schedule_label(tr("schedules.colName")));
        }
        let name_on = self.input_focused(K_NAME);
        let name_look = Look {
            mono: false,
            size: if self.mission.open { 14. } else { 18. },
            medium: true,
        };
        body.push(
            div()
                .flex_none()
                .flex()
                .items_center()
                .px(px(10.))
                .py(px(4.))
                .rounded(px(6.))
                .mx(px(-10.))
                .when(
                    self.mission.open || name_on || self.input_text(K_NAME).is_empty(),
                    |d| d.bg(rgba_of(t.text, 0.06)),
                )
                .when(name_on, |d| {
                    d.border_1()
                        .border_color(rgb(t.text_3))
                        .px(px(9.))
                        .py(px(3.))
                })
                .relative()
                .when(!f.making, |d| {
                    d.cursor_text()
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.input_focus = Some(K_NAME.to_owned());
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .children(self.sheet_marker())
                        .child(self.stop(K_NAME, Kind::Field, 0., 6., cx))
                })
                .child(self.input_el(
                    K_NAME,
                    name_look,
                    t.text,
                    tr("schedules.colName"),
                    window,
                    cx,
                ))
                .into_any_element(),
        );
        if self.settings.is_none() && !self.mission.open {
            let face = match &f.target {
                Some(Target::Skipper(owner)) => {
                    self.face((owner != "grand").then_some(owner.as_str()), 48.)
                }
                Some(Target::Type { project, .. }) => self.series_lead(None, Some(project)),
                None => self.series_lead(None, s.and_then(target_project)),
            };
            if let Some(s) = s {
                body.push(self.series_state(s));
                if st.failed_uid.as_ref() == f.uid.as_ref()
                    && let Some(e) = &st.error
                {
                    body.push(self.schedule_err(e));
                }
            }
            let top = div()
                .flex()
                .items_center()
                .gap(px(16.))
                .child(face)
                .child(div().flex_1().min_w_0().flex().flex_col().children(body));
            body = vec![top.into_any_element()];
        }
        // A command, with its time limit and what makes its agent step run.
        if let Some(s) = s
            && let Some(command) = &s.schedule.command
        {
            let gate_word = match s.schedule.gate.as_deref() {
                Some("on-fail") => tr("schedules.gate.on-fail"),
                Some("on-output") => tr("schedules.gate.on-output"),
                _ => tr("schedules.gate.always"),
            };
            let gate = s.schedule.target.as_ref().map(|_| gate_word.to_owned());
            let limit = i18n::arg(
                "schedules.seconds",
                "n",
                s.schedule.timeout.unwrap_or(schedule::TIMEOUT),
            );
            body.push(self.schedule_label(tr("schedules.command")));
            body.push(
                div()
                    .flex_none()
                    .font_family("JetBrains Mono")
                    .text_size(px(12.))
                    .text_color(rgb(t.text))
                    .child(command.clone())
                    .into_any_element(),
            );
            body.push(
                self.schedule_note(
                    gate.into_iter()
                        .chain([limit])
                        .collect::<Vec<_>>()
                        .join(" · "),
                ),
            );
        }

        // For and the task. A schedule with no agent step has neither.
        let agent_step = s.is_none_or(|s| s.schedule.target.is_some());
        if agent_step {
            body.push(self.schedule_label(tr("schedules.for")));
            match (&f.target, s) {
                (Some(x), _) => {
                    let fixed =
                        f.goal().is_some() || s.is_some_and(|s| s.schedule.command.is_some());
                    let fresh = !fixed || s.is_some_and(|s| s.schedule.project.is_some());
                    body.push(self.sched_for_sentence(x, st, fixed, fresh, cx));
                    // A pick that is only missing shows in its picker.
                    let faults: Vec<String> = self
                        .sched_faults(x)
                        .into_iter()
                        .filter(|x| !x.1)
                        .map(|x| x.0)
                        .collect();
                    body.extend(faults.iter().map(|e| self.schedule_err(e)));
                }
                // A named pane: the page does not change it.
                (None, Some(s)) => body.push(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(px(14.))
                        .children(self.schedule_tag(target_project(s)))
                        .child(self.sched_target_text(s))
                        .into_any_element(),
                ),
                (None, None) => {}
            }

            body.push(self.schedule_label(tr("schedules.task")));
            // Never an empty field in place of a task that was not read: a save would replace it.
            if f.saved_text.is_some() || f.text_typed {
                if !f.making && self.settings.is_none() {
                    st.stop(Stop::Field(K_TEXT));
                }
                let text_on = self.input_focused(K_TEXT);
                let empty = self.input_text(K_TEXT).is_empty();
                let text_look = Look {
                    mono: false,
                    size: 14.,
                    medium: false,
                };
                body.push(
                    div()
                        .flex_none()
                        .flex()
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(6.))
                        .mx(px(-10.))
                        .when(!empty && !self.mission.open, |d| d.mt(px(-8.)))
                        .when(self.mission.open, |d| d.min_h(px(48.)))
                        .when(empty && !self.mission.open, |d| d.min_h(px(80.)))
                        .when(self.mission.open || text_on || empty, |d| {
                            d.bg(rgba_of(t.text, 0.06))
                        })
                        .when(text_on, |d| {
                            d.border_1()
                                .border_color(rgb(t.text_3))
                                .px(px(9.))
                                .py(px(7.))
                        })
                        .relative()
                        .when(!f.making, |d| {
                            d.cursor_text()
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.input_focus = Some(K_TEXT.to_owned());
                                        cx.stop_propagation();
                                        cx.notify();
                                    }),
                                )
                                .children(self.sheet_marker())
                                .child(self.stop(K_TEXT, Kind::Field, 0., 6., cx))
                        })
                        .child(self.input_el(K_TEXT, text_look, t.text, "", window, cx))
                        .into_any_element(),
                );
            }
            if let Some(e) = &f.text_err {
                body.push(self.schedule_err(e));
            }
        }

        body.extend(self.schedule_rules(f, s, window, cx));
        if !self.mission.open || self.settings.is_some() {
            body.push(self.schedule_footer(f, cx));
        }
        // `.sp`: the page, 720px wide at most.
        div()
            .w_full()
            .max_w(px(720.))
            .flex_none()
            .flex()
            .flex_col()
            .px(px(16.))
            .py(px(12.))
            .text_color(rgb(t.text_2))
            .when(f.making, |d| d.opacity(0.6))
            .when(self.settings.is_none(), |d| self.schedule_keys(d, cx))
            .children(body)
            .into_any_element()
    }

    /// The page: its head, then the schedules, or the page of the open schedule.
    pub fn page_schedules(&self, window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let st = &self.ledger.editor;
        if st.form.is_some() {
            return vec![self.schedule_bar(cx), self.schedule_body(window, cx)];
        }
        let mut acts = Vec::new();
        acts.push(self.schedule_btn(
            "sched-add".to_owned(),
            tr("schedules.add"),
            Btn::Go,
            true,
            cx,
            |this, cx| this.open_schedule(None, cx),
        ));
        let mut rows = vec![self.set_head(tr("settings.tab.schedules"), acts, cx)];
        if let Some(e) = st.error.as_deref().or(st.read_error.as_deref()) {
            rows.push(self.set_error(e));
        }
        rows.push(self.set_cols(&[
            (COLS[0], ""),
            (COLS[1], tr("schedules.colName")),
            (COLS[2], tr("schedules.colWhen")),
            (COLS[3], tr("schedules.colTarget")),
            (COLS[4], tr("schedules.colNextRun")),
            (COLS[5], tr("schedules.colLastRun")),
            (COLS[6], ""),
        ]));
        rows.extend(st.list.iter().map(|s| self.schedule_row(s, st, cx)));
        rows
    }
}
