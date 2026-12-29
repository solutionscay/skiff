//! Join the ledger to the run it addressed, even when a session id was reused.
//! `placeTasks`, `stretchesOf`, `stackTasks`, `fitWords` and `sumsOf` of the
//! desktop app's `recorderModel.ts`, and the words of its `recorder.ts`.
use crate::i18n;
use super::{Lane, LaneKind, MIN, Recorder, SEC, St, navigator::duration};
use crate::{Workspace, mission::key_parts};
use gpui::Context;
use skiff_client::{
    ledger::{self, Row},
    schedule::cron::parse_utc,
};
use skiff_core::session::{SessionInfo, SessionState};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Tone {
    Work,
    Ask,
    Done,
    Failed,
    Unsent,
}

/// A state a task had, as the Host's event log keeps it.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Phase {
    Pending,
    Sent,
    Blocked,
    Done,
}

/// A part of a block in one state. `to` `None`: it ends at now.
pub(super) struct Stretch {
    pub from: f64,
    pub to: Option<f64>,
    pub state: Phase,
}

/// A word of a block. Tier 0 is the title. Tier 1 (the need word, the
/// outcome, "stalled", "elsewhere") goes in before tier 2 (the plan's
/// title, "sent ×N", "Result flushed", "reported", the commit).
pub(super) struct Word {
    pub text: String,
    pub tier: u8,
    /// `t`: the title. `f`: failed. `c`: the commit. A space: a quiet word.
    pub kind: char,
}

pub(super) struct Mark {
    pub key: String,
    pub lane: String,
    pub from: Option<String>,
    pub start: f64,
    pub end: Option<f64>,
    /// Where its block ends: its end, else the end of the session it ran on. `None`: now.
    pub stop: Option<f64>,
    pub row: usize,
    pub next: f64,
    pub tone: Tone,
    pub title: String,
    pub task: Row,
    pub result: bool,
    pub handoff: bool,
    pub pending: bool,
    /// The word of its need now, as its Ledger row has it.
    need: Option<&'static str>,
    /// An agent asks approval on it now.
    approval: bool,
    /// The first task of its plan: the plan's title.
    plan_title: Option<String>,
    /// How many times the ledger sent its text into a pane.
    sends: u32,
    /// A hand-off's tasks: reported, and in all.
    reported: Option<(usize, usize)>,
    /// Its states in turn. Empty: one plain block.
    pub stretches: Vec<Stretch>,
}
impl Mark {
    pub fn overlaps(&self, a: f64, b: f64, now: f64) -> bool {
        self.start <= b && self.stop.unwrap_or(now) >= a
    }

    /// The words after the title: the need word now, the outcome, and the
    /// chips that are words. Each from its field.
    fn chips(&self) -> Vec<Word> {
        let r = &self.task;
        let word = |text: &str, tier: u8, kind: char| Word {
            text: text.to_owned(),
            tier,
            kind,
        };
        let mut out = Vec::new();
        if let Some(need) = self.need {
            out.push(word(need, 1, ' '));
        }
        match r.outcome.as_deref() {
            Some("failed") => out.push(word(i18n::tr("recorder.failed"), 1, 'f')),
            Some("interrupted") => out.push(word(i18n::tr("recorder.interrupted"), 1, ' ')),
            Some("unobserved") => out.push(word(i18n::tr("recorder.unobserved"), 1, ' ')),
            _ => {}
        }
        if r.gone_at.is_some() && self.need.is_none() {
            out.push(word(i18n::tr("ledger.needGone"), 1, ' '));
        }
        if !self.result && r.flushed_at.is_some() {
            out.push(word(i18n::tr("ledger.resultFlushed"), 2, ' '));
        }
        if r.elsewhere {
            out.push(word(i18n::tr("ledger.elsewhere"), 1, ' '));
        }
        if let Some((count, total)) = self.reported {
            out.push(word(&i18n::fill(i18n::tr("recorder.reportedOf"), &[("count", &count.to_string()), ("total", &total.to_string())]), 2, ' '));
        } else if self.handoff && r.reported_at.is_some() {
            out.push(word(i18n::tr("recorder.reported"), 2, ' '));
        }
        out
    }

    /// A block's words: the title, the plan's title, "sent ×N", the chips,
    /// "stalled" and the commit. An amber part says "asks approval" or
    /// "blocked" already.
    pub fn words(&self, stalled: bool) -> Vec<Word> {
        let mut out = vec![Word {
            text: self.title.clone(),
            tier: 0,
            kind: 't',
        }];
        if let Some(plan) = &self.plan_title {
            out.push(Word {
                text: plan.clone(),
                tier: 2,
                kind: ' ',
            });
        }
        if self.sends > 1 {
            out.push(Word {
                text: i18n::arg("recorder.sentAgain", "count", &self.sends),
                tier: 2,
                kind: ' ',
            });
        }
        let blocked = self.stretches.iter().any(|s| s.state == Phase::Blocked);
        let said = self.need.filter(|_| self.approval || blocked);
        out.extend(
            self.chips()
                .into_iter()
                .filter(|w| Some(w.text.as_str()) != said),
        );
        if stalled {
            out.push(Word {
                text: i18n::tr("recorder.stalled").into(),
                tier: 1,
                kind: ' ',
            });
        }
        if let Some(commit) = &self.task.commit_ref {
            out.push(Word {
                text: commit.chars().take(7).collect(),
                tier: 2,
                kind: 'c',
            });
        }
        out
    }

    /// A block's tooltip: the title, the state, its start and end, how long
    /// it took, each stretch, the other words, the commit and the sender.
    pub fn said(&self, now: f64, sender: &str) -> String {
        let clock = |ms: f64| crate::mission::clock_time(ms as u64);
        let state = if self.pending {
            i18n::tr("recorder.pending")
        } else if let Some(need) = self.need {
            need
        } else if self.end.is_some() {
            i18n::tr("state.done")
        } else {
            i18n::tr("state.working")
        };
        let stop = self.end.unwrap_or(now);
        let mut out: Vec<String> = Vec::new();
        if self.sends > 1 {
            out.push(i18n::arg("recorder.sentAgain", "count", &self.sends));
        }
        out.extend(self.plan_title.clone());
        out.push(self.title.clone());
        out.push(state.to_owned());
        out.push(i18n::fill(i18n::tr("recorder.span"), &[("start", &clock(self.start)), ("end", &clock(stop))]));
        out.push(duration(stop - self.start));
        for s in &self.stretches {
            let word = match s.state {
                Phase::Pending => i18n::tr("recorder.pending"),
                Phase::Sent => i18n::tr("recorder.sent"),
                Phase::Blocked => i18n::tr("ledger.needBlocked"),
                Phase::Done => i18n::tr("state.done"),
            };
            out.push(i18n::fill(i18n::tr("recorder.stretch"), &[("state", word), ("start", &clock(s.from))]));
        }
        out.extend(
            self.chips()
                .into_iter()
                .map(|w| w.text)
                .filter(|w| w != state),
        );
        out.extend(self.task.commit_ref.clone());
        out.push(sender.to_owned());
        out.join(" · ")
    }
}

/// The words of a block that fit in `room` px, all or nothing: the title
/// whole, or a long one cut with at least `least` px of it, then tier 1 and
/// tier 2, each word whole. `widths`: each word's tier and width, the title
/// first. `icon`: the px the result icon takes with its gap, 0 for none.
/// The answer: the words that stay, the title is cut, the icon has its
/// place. `None`: no word fits.
pub(super) fn fit_words(
    widths: &[(u8, f32)],
    room: f32,
    gap: f32,
    least: f32,
    icon: f32,
) -> Option<(Vec<usize>, bool, bool)> {
    let &(_, title) = widths.first()?;
    if title > room && room < least {
        return None;
    }
    // A cut name leaves the icon its place when enough of the name still shows.
    let with_icon = icon > 0. && (title + icon <= room || (title > room && room - icon >= least));
    let avail = room - if with_icon { icon } else { 0. };
    if title > avail {
        return Some((vec![0], true, with_icon));
    }
    let mut used = title;
    let mut keep = vec![0];
    for tier in [1, 2] {
        for (i, &(t, w)) in widths.iter().enumerate().skip(1) {
            if t != tier || used + gap + w > avail {
                continue;
            }
            used += gap + w;
            keep.push(i);
        }
    }
    keep.sort_unstable();
    Some((keep, false, with_icon))
}

/// What is left of `[a, b]` outside `spans`, which come in start order.
pub(super) fn outside(mut a: f32, b: f32, spans: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let mut out = Vec::new();
    for &(x0, x1) in spans {
        if x1 <= a {
            continue;
        }
        if x0 >= b {
            break;
        }
        if x0 > a {
            out.push((a, x0));
        }
        a = a.max(x1);
    }
    if a < b {
        out.push((a, b));
    }
    out
}

/// A block's stretches: one for each state its task had from `start` to
/// `end`, from its changes. None, so one plain block: with no changes, with
/// a send before `kept` (the log does not hold its start), or with a state
/// this app does not know.
fn stretches_of(
    changes: &[(f64, String)],
    kept: Option<f64>,
    sent: f64,
    start: f64,
    end: Option<f64>,
) -> Vec<Stretch> {
    if changes.is_empty() || kept.is_none_or(|k| sent < k) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (i, (at, state)) in changes.iter().enumerate() {
        let state = match state.as_str() {
            "pending" => Phase::Pending,
            "sent" => Phase::Sent,
            "blocked" => Phase::Blocked,
            "done" => Phase::Done,
            _ => return Vec::new(),
        };
        let next = changes.get(i + 1).map(|c| c.0).or(end);
        let from = if i == 0 { start } else { at.max(start) };
        let to = next.map(|n| end.map_or(n, |e| n.min(e)).max(from));
        // A state that ended before the block starts draws nothing. The last one stays: it is the state at the end.
        if to.is_some_and(|t| t <= start) && i + 1 < changes.len() {
            continue;
        }
        out.push(Stretch {
            from: end.map_or(from, |e| from.min(e)),
            to,
            state,
        });
    }
    out
}

/// How the Ledger sees a row now.
#[derive(Clone, Copy, PartialEq)]
enum Look {
    Pending,
    Sent,
    Approval,
    Blocked,
    Interrupted,
    Gone,
    Exited,
    Done,
}

impl Look {
    /// `s`: the session with the row's pane id.
    fn of(r: &Row, s: Option<&SessionInfo>) -> Look {
        if r.elsewhere {
            return match r.state.as_str() {
                "done" => Look::Done,
                "pending" => Look::Pending,
                _ => Look::Sent,
            };
        }
        // Done because the pane went: it has no result to show for it.
        if r.state == "done" {
            return if r.gone_at.is_some() {
                Look::Gone
            } else {
                Look::Done
            };
        }
        // Not sent yet: no agent was on it, so a pane that went takes nothing from it.
        if r.state == "pending" {
            return Look::Pending;
        }
        let Some(s) = s else { return Look::Gone };
        if r.interrupted_in(Some(s)) {
            return Look::Interrupted;
        }
        if r.state == "blocked" {
            return Look::Blocked;
        }
        match s.state {
            SessionState::Waiting => Look::Approval,
            SessionState::Done => Look::Exited,
            _ => Look::Sent,
        }
    }

    /// The word of a state that needs the person.
    fn need(self) -> Option<&'static str> {
        Some(match self {
            Look::Approval => i18n::tr("ledger.needApproval"),
            Look::Blocked => i18n::tr("ledger.needBlocked"),
            Look::Interrupted => i18n::tr("ledger.needRestarted"),
            Look::Gone => i18n::tr("ledger.needGone"),
            Look::Exited => i18n::tr("ledger.needExited"),
            _ => return None,
        })
    }
}

/// What a lit lane or task opens.
pub(super) enum Target {
    /// A session of the lane's Host.
    Pane(String),
    /// The result of the task with this uid.
    Result(String),
}

fn stamp(s: &str) -> Option<f64> {
    Some(parse_utc(s)? as f64 * SEC)
}

impl Workspace {
    /// The Host's rows for the blocks: the Ledger panel's, and the work of
    /// the log's read that the panel no longer keeps. A schedule's run has
    /// no block. The plans stay: a plan's title leads its first task.
    pub(super) fn recorder_rows(&self) -> Vec<Row> {
        let mut rows = self.mission_rows();
        if let Some(log) = &self.mission.rec.log {
            let ids: HashSet<_> = rows.iter().map(|r| r.uid.clone()).collect();
            rows.extend(log.tasks.iter().filter(|r| !ids.contains(&r.uid)).cloned());
        }
        rows.retain(|r| r.schedule.is_none());
        rows
    }

    /// Each task's block, from the same rows as the Ledger. A task draws on
    /// the lane of the session it joins, from its send, or from the
    /// session's start when the session started for it. Its tick comes from
    /// its owner's lane. A hand-off draws on its target Skipper's lane. An
    /// `elsewhere` task, and a pending one with no session, draw on the
    /// owner's lane with no tick. A task with no lane draws nothing.
    pub(super) fn recorder_marks(&self, lanes: &[Lane], rows: Vec<Row>, slack: f64) -> Vec<Mark> {
        let mut marks = Vec::new();
        let keys: HashSet<&str> = lanes.iter().map(|l| l.key.as_str()).collect();
        let mut runs: HashMap<&str, Vec<_>> = HashMap::new();
        for l in lanes {
            for r in &l.runs {
                runs.entry(&r.id).or_default().push((l, r));
            }
        }
        let log = self.mission.rec.log.as_ref();
        let titles: HashMap<&str, String> = rows
            .iter()
            .filter(|r| r.is_plan())
            .map(|r| (r.uid.as_str(), Self::row_title(r)))
            .collect();
        // A hand-off's tasks: reported, and in all.
        let mut kids: HashMap<&str, (usize, usize)> = HashMap::new();
        for r in rows.iter().filter(|r| r.kind == "task") {
            if let Some(parent) = r.parent.as_deref() {
                let n = kids.entry(parent).or_default();
                n.0 += usize::from(r.reported_at.is_some());
                n.1 += 1;
            }
        }
        // The plan of each mark, to find the first task of each plan.
        let mut plans: Vec<Option<String>> = Vec::new();
        for r in &rows {
            if r.is_plan() {
                continue;
            }
            let Some(sent) = stamp(&r.sent_at) else {
                continue;
            };
            // A done task ends at `updated_at` (it can end late); a hand-off at `closed_at`.
            let end = r
                .closed_at
                .as_deref()
                .filter(|_| r.is_handoff())
                .or_else(|| (r.state == "done").then_some(r.updated_at.as_str()))
                .and_then(stamp)
                .map(|v| v.max(sent));
            let scope = |s: &str| Some(format!("scope:{s}")).filter(|k| keys.contains(k.as_str()));
            let owner = scope(&r.owner);
            let (lane, from, start, over) = if r.is_handoff() {
                let Some(lane) = scope(&r.project) else {
                    continue;
                };
                (lane, owner, sent, None)
            } else {
                let list = r
                    .pane_id
                    .as_deref()
                    .filter(|_| !r.elsewhere)
                    .and_then(|id| runs.get(id));
                // The run it joins: the session with its `pane_gen` as its start. With none (an
                // older ledger), the newest run that started at or before the send, else the first.
                let at = list.and_then(|list| match r.pane_gen {
                    Some(generation) => list
                        .iter()
                        .find(|(_, run)| run.generation == generation as f64),
                    None => list
                        .iter()
                        .filter(|(_, run)| run.generation <= sent)
                        .max_by(|a, b| a.1.generation.total_cmp(&b.1.generation))
                        .or_else(|| {
                            list.iter()
                                .min_by(|a, b| a.1.generation.total_cmp(&b.1.generation))
                        }),
                });
                if let Some((l, run)) = at {
                    // An open task on a session that ended stops there.
                    let over = (l.kind == LaneKind::Worker && l.live.is_none())
                        .then(|| l.runs.last().and_then(|r| r.end))
                        .flatten();
                    let from = owner.filter(|o| *o != l.key);
                    (l.key.clone(), from, sent.max(run.start), over)
                } else if r.elsewhere || (r.pane_id.is_none() && r.state == "pending") {
                    let Some(lane) = owner else { continue };
                    (lane, None, sent, None)
                } else {
                    continue;
                }
            };
            let pane = r
                .pane_id
                .as_deref()
                .and_then(|id| self.find(id))
                .map(|i| &self.screens[i].info);
            let look = Look::of(r, pane);
            let pending = r.state == "pending";
            // How it stands. An open task whose pane went or exited is over: gray, with its need in words.
            let tone = if r.outcome.as_deref() == Some("failed") {
                Tone::Failed
            } else if end.is_some() {
                Tone::Done
            } else if pending {
                Tone::Unsent
            } else {
                match look {
                    Look::Blocked | Look::Approval => Tone::Ask,
                    Look::Sent => Tone::Work,
                    _ => Tone::Done,
                }
            };
            let result = self.mission_result(&r.uid)
                || log.is_some_and(|l| l.results.contains(&r.uid));
            let plan = r
                .parent
                .as_deref()
                .filter(|p| titles.contains_key(p))
                .map(str::to_owned);
            plans.push(plan);
            let changes = log.and_then(|l| l.changes.get(&r.uid));
            marks.push(Mark {
                key: format!("t:{}", r.uid),
                from,
                lane,
                start,
                end,
                stop: end.or(over.map(|o: f64| o.max(start))),
                row: 0,
                next: f64::INFINITY,
                tone,
                title: Self::row_title(r),
                result,
                handoff: r.is_handoff(),
                pending,
                need: look
                    .need()
                    .filter(|_| r.bucket != Some(ledger::FINISHED) && r.state != "done"),
                approval: look == Look::Approval,
                plan_title: None,
                sends: log.and_then(|l| l.sends.get(&r.uid)).copied().unwrap_or(0),
                reported: kids
                    .get(r.uid.as_str())
                    .copied()
                    .filter(|n| r.is_handoff() && n.1 > 1),
                stretches: stretches_of(
                    changes.map(Vec::as_slice).unwrap_or_default(),
                    log.and_then(|l| l.changes_from),
                    sent,
                    start,
                    end,
                ),
                task: r.clone(),
            });
        }
        // The plan's title leads the words of its first task.
        let mut firsts: HashMap<&str, usize> = HashMap::new();
        for (i, plan) in plans.iter().enumerate() {
            let Some(plan) = plan.as_deref() else {
                continue;
            };
            let first = firsts.entry(plan).or_insert(i);
            if marks[i].start < marks[*first].start {
                *first = i;
            }
        }
        for (plan, i) in firsts {
            marks[i].plan_title = titles.get(plan).cloned();
        }
        marks.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.key.cmp(&b.key)));
        // The rows of blocks: a task takes the first row that is free at its
        // start, else the row that frees first. A row is free up to `slack`
        // ms early, and the earlier block ends where the next starts.
        let mut ends: HashMap<String, [Option<usize>; 3]> = HashMap::new();
        for i in 0..marks.len() {
            let m = &marks[i];
            let last = ends.entry(m.lane.clone()).or_default();
            let stop = |j: &Option<usize>| {
                j.map_or(f64::NEG_INFINITY, |j| marks[j].stop.unwrap_or(f64::INFINITY))
            };
            let row = last
                .iter()
                .position(|j| stop(j) - slack <= m.start)
                .unwrap_or_else(|| {
                    (0..3)
                        .min_by(|&a, &b| stop(&last[a]).total_cmp(&stop(&last[b])))
                        .unwrap()
                });
            if let Some(prev) = last[row].replace(i) {
                marks[prev].next = marks[i].start
            }
            marks[i].row = row;
        }
        marks
    }

    /// A task's sender: Admiral, or the owning Skipper.
    pub(super) fn recorder_sender(&self, owner: &str) -> String {
        if owner == ledger::GRAND {
            self.main_name.clone()
        } else {
            let name = owner.strip_prefix("fleet:").unwrap_or(owner);
            format!("{name} {}", self.skipper_word)
        }
    }

    /// The lit lane or task goes to its pane or its result, on its Host.
    pub(super) fn recorder_act(
        &mut self,
        max: bool,
        alt: bool,
        click: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(lit) = self.mission.rec.board_lit.clone() else {
            return;
        };
        let Some((host, key)) = key_parts(&lit) else {
            return;
        };
        let block = self.mission.board.blocks.iter().find(|b| b.host == host && b.up);
        let Some(route) = block.and_then(|b| b.route) else {
            return;
        };
        let target = self
            .with_host(route, |this| this.recorder_target(key, max, alt, click))
            .flatten();
        match target {
            Some(Target::Pane(id)) => self.mission_to(route, id, max),
            Some(Target::Result(uid)) => {
                self.close_mission(None, false);
                self.with_host(route, |this| this.recorder_result(uid, cx));
            }
            None => {}
        }
    }

    /// The result icon of the lit task: its result, on its Host.
    pub(super) fn recorder_result_lit(&mut self, cx: &mut Context<Self>) {
        let Some(lit) = self.mission.rec.board_lit.clone() else {
            return;
        };
        let Some((host, key)) = key_parts(&lit) else {
            return;
        };
        let Some(uid) = key.strip_prefix("t:").map(str::to_owned) else {
            return;
        };
        let block = self.mission.board.blocks.iter().find(|b| b.host == host && b.up);
        let Some(route) = block.and_then(|b| b.route) else {
            return;
        };
        self.close_mission(None, false);
        self.with_host(route, |this| this.recorder_result(uid, cx));
    }

    /// In a Host's context: opens the task's result. A remote Host's
    /// result opens as its Ledger row opens it.
    fn recorder_result(&mut self, uid: String, cx: &mut Context<Self>) {
        if self.remote() {
            return self.open_remote_result(&uid, cx);
        }
        self.bg(
            cx,
            move || {
                let file = ledger::path().map_err(|e| format!("{e:#}"))?;
                ledger::result_here(&file, &uid, dirs::home_dir().as_deref())
                    .map_err(|e| format!("{e:#}"))
            },
            |this, path, cx| match path {
                Ok(path) => this.open_path(path, cx),
                Err(e) => this.error = Some(e),
            },
        );
    }

    /// In a Host's context: the Ledger's click, icon and maximize targets
    /// of the lane or task `key`. Resolve against the current sessions.
    fn recorder_target(&self, key: &str, max: bool, alt: bool, click: bool) -> Option<Target> {
        let rec = &self.mission.rec;
        let Some(m) = rec.marks.iter().find(|m| m.key == key) else {
            return rec
                .lanes
                .iter()
                .find(|l| l.key == key)
                .and_then(Lane::live_id)
                .map(str::to_owned)
                .filter(|id| {
                    self.find(id)
                        .is_some_and(|i| self.screens[i].info.state != SessionState::Done)
                })
                .map(Target::Pane);
        };
        let r = &m.task;
        let pane = r
            .pane_id
            .as_ref()
            .filter(|id| !r.elsewhere && self.find(id).is_some())
            .cloned();
        let gone = r.gone_at.is_some()
            || (!r.elsewhere && pane.is_none() && !matches!(r.state.as_str(), "done" | "pending"));
        enum Open {
            Pane(String),
            Result,
        }
        let result = m.result.then_some(Open::Result);
        let interrupted = pane
            .as_deref()
            .and_then(|id| self.find(id))
            .is_some_and(|i| r.interrupted_in(Some(&self.screens[i].info)));
        let pane = pane.filter(|_| !gone).map(Open::Pane);
        let (primary, icon) = if r.bucket == Some(ledger::FINISHED) {
            if pane.is_some() {
                (pane, result)
            } else {
                (result, None)
            }
        } else if gone {
            (
                result.or_else(|| {
                    self.owner_of(&r.owner)
                        .map(|i| Open::Pane(self.screens[i].info.id.clone()))
                }),
                None,
            )
        } else if r.state == "done" {
            (result, pane)
        } else if interrupted {
            (pane, result)
        } else {
            (pane, None)
        };
        let target = if max {
            [primary, icon]
                .into_iter()
                .flatten()
                .find(|x| matches!(x, Open::Pane(_)))
        } else if click && m.result && m.tone != Tone::Ask {
            Some(Open::Result)
        } else if alt {
            icon
        } else {
            primary
        };
        target.map(|t| match t {
            Open::Pane(id) => Target::Pane(id),
            Open::Result => Target::Result(r.uid.clone()),
        })
    }
}

#[derive(Default)]
struct Sum {
    needs: usize,
    working: usize,
    done: usize,
    failed: usize,
    waited: f64,
}
impl Sum {
    /// The sum's parts, each with its mark: `w` needs the person, `f`
    /// failed, `r` works, and a space for the quiet ones.
    fn words(self) -> Vec<(char, String)> {
        let mut words = vec![];
        if self.needs > 0 {
            words.push(('w', i18n::tn("ledger.needsYou", self.needs, &[])))
        }
        for (n, text, mark) in [
            (self.failed, "recorder.sumFailed", 'f'),
            (self.working, "recorder.sumWorking", 'r'),
            (self.done, "recorder.sumDone", ' '),
        ] {
            if n > 0 {
                words.push((mark, i18n::tn(text, n, &[])))
            }
        }
        if self.waited >= MIN {
            words.push((' ', i18n::arg("recorder.sumWaited", "time", &duration(self.waited))))
        }
        words
    }
}

impl Recorder {
    pub(super) fn update_lanes(&mut self, all: Vec<Lane>, now: f64) {
        let (a, b) = self.win.range(now);
        let full = self.sweep == 0. || now - self.sweep >= 60. * SEC;
        if full {
            self.sweep = now
        }
        let prev: HashSet<_> = self.lanes.iter().map(|l| l.key.clone()).collect();
        let mut base = HashSet::new();
        let mut active = HashSet::new();
        let mut sums: HashMap<String, Sum> = HashMap::new();
        let mut sends = HashSet::new();
        // Each lane's tasks as the sums count them. A hand-off counts for its sender.
        let mut own: HashMap<&str, Vec<&Mark>> = HashMap::new();
        for m in &self.marks {
            if m.start >= a
                && m.start <= b
                && let Some(k) = &m.from
            {
                sends.insert(k.as_str());
            }
            let key = if m.handoff {
                m.from.as_deref()
            } else {
                Some(m.lane.as_str())
            };
            if let Some(key) = key {
                own.entry(key).or_default().push(m);
            }
        }
        let inner = (f32::from(self.bounds.get().size.width) - 28.).max(1.) as f64;
        let span = self.strip.e - self.strip.s;
        self.slice = [
            1., 2., 5., 10., 15., 20., 30., 60., 120., 180., 240., 360., 720., 1440.,
        ]
        .into_iter()
        .map(|v| v * MIN)
        .find(|&v| v * inner >= 5. * span)
        .unwrap_or(1440. * MIN);
        let off = super::local(self.strip.s).0;
        let first = ((self.strip.s + off) / self.slice).floor() * self.slice - off;
        let n = (((self.strip.e - first) / self.slice).ceil() as usize).min(10000);
        self.columns = (0..n)
            .map(|i| (first + i as f64 * self.slice, [0; 3]))
            .collect();
        let mut level = vec![0; n];
        // The Host's log drops a working span shorter than 1 px of the
        // window. A direct read of the log leaves them out the same way.
        let least = (b - a) / f64::from(f32::from(self.time.get().size.width)).max(1.);
        for l in &all {
            let sum = sums.entry(l.group.clone()).or_default();
            // A Skipper lane can contain several runs. Only its live
            // session and open tasks contribute to the current counts.
            let state = l.live.as_ref().map(|(_, state)| *state);
            let mut needs = state == Some(SessionState::Waiting);
            let mut work = state == Some(SessionState::Working);
            let mut busy = needs || work || sends.contains(l.key.as_str());
            // The waits of the session and the blocked time of its tasks, as one set of spans.
            let mut waits: Vec<(f64, f64)> = Vec::new();
            level.fill(0);
            for r in &l.runs {
                let stop = r.end.unwrap_or(now);
                if r.start <= b && stop >= a {
                    base.insert(l.key.clone());
                    base.insert(l.group.clone());
                }
                for (i, p) in r.points.iter().enumerate() {
                    if !matches!(p.state, Some(St::Waiting | St::Working)) {
                        continue;
                    }
                    let wait = p.state == Some(St::Waiting);
                    let end = r.points.get(i + 1).map_or(stop, |p| p.at.min(stop));
                    if p.at <= b && end >= a {
                        busy |= wait || end - p.at >= least;
                        if wait {
                            waits.push((p.at.max(r.start).max(a), end.min(b)))
                        }
                    }
                    let lo = ((p.at - first) / self.slice).floor() as usize;
                    let hi = ((end - first) / self.slice).ceil() as usize;
                    if let Some(slice) = level.get_mut(lo..hi.min(n)) {
                        for v in slice {
                            *v = (*v).max(if wait { 2 } else { 1 })
                        }
                    }
                }
            }
            for m in self.marks.iter().filter(|m| m.lane == l.key) {
                busy |= m.overlaps(a, b, now);
                if let Some(end) = m.end
                    && m.tone == Tone::Failed
                    && end >= first
                    && let Some(v) = level.get_mut(((end - first) / self.slice) as usize)
                {
                    *v = 3
                }
            }
            for m in own.get(l.key.as_str()).into_iter().flatten() {
                // A hand-off is open for its target, not for its sender.
                needs |= !m.handoff && m.tone == Tone::Ask;
                work |= !m.handoff && m.tone == Tone::Work;
                // A task counts in the window it ended in.
                if m.end.is_some_and(|e| e >= a && e <= b) {
                    if m.tone == Tone::Failed {
                        sum.failed += 1
                    } else {
                        sum.done += 1
                    }
                }
                for s in m.stretches.iter().filter(|s| s.state == Phase::Blocked) {
                    waits.push((s.from.max(a), s.to.unwrap_or(now).min(b)));
                }
            }
            waits.sort_by(|p, q| p.0.total_cmp(&q.0));
            let mut to = a;
            for (from, end) in waits {
                sum.waited += (end - from.max(to)).max(0.);
                to = to.max(end);
            }
            if a <= now && b >= now {
                if needs {
                    sum.needs += 1
                } else if work {
                    sum.working += 1
                }
            }
            for (i, &v) in level.iter().enumerate() {
                if v > 0 {
                    self.columns[i].1[v - 1] += 1
                }
            }
            if !full && prev.contains(&l.key) {
                base.insert(l.key.clone());
                if !self.show_quiet {
                    busy = true
                }
            }
            if busy && base.contains(&l.key) {
                active.insert(l.key.clone());
                active.insert(l.group.clone());
            }
        }
        self.sums = sums.into_iter().map(|(k, v)| (k, v.words())).collect();
        self.quiet = base.difference(&active).count();
        let old_lane = self
            .stops
            .iter()
            .find(|(key, _)| Some(key) == self.lit.as_ref())
            .map(|(_, lane)| lane.clone());
        let before = std::mem::take(&mut self.lanes);
        self.lanes = all
            .into_iter()
            .filter(|l| base.contains(&l.key) && (self.show_quiet || active.contains(&l.key)))
            .collect();
        self.stops.clear();
        for l in &self.lanes {
            self.stops.push((l.key.clone(), l.key.clone()));
            self.stops.extend(
                self.marks
                    .iter()
                    .filter(|m| m.lane == l.key && m.overlaps(a, b, now))
                    .map(|m| (m.key.clone(), l.key.clone())),
            );
        }
        // The lit lane left: the lane above it in its group that still shows takes the light.
        if !self.stops.iter().any(|(k, _)| Some(k) == self.lit.as_ref()) {
            self.lit = old_lane
                .and_then(|lane| before.iter().position(|l| l.key == lane))
                .and_then(|i| {
                    before[..=i]
                        .iter()
                        .rev()
                        .find(|l| {
                            l.group == before[i].group
                                && self.lanes.iter().any(|n| n.key == l.key)
                        })
                        .map(|l| l.key.clone())
                });
        }
    }

    pub(super) fn rows(&self, l: &Lane, a: f64, b: f64, now: f64) -> usize {
        self.marks
            .iter()
            .filter(|m| m.lane == l.key && m.overlaps(a, b, now))
            .map(|m| m.row + 1)
            .max()
            .unwrap_or(1)
    }
}
