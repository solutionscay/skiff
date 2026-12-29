//! Join the ledger to the run it addressed, even when a session id was reused.
use super::{Lane, MIN, Recorder, SEC, St, navigator::duration};
use crate::{Workspace, mission::key_parts};
use gpui::Context;
use skiff_client::{
    ledger::{self, Row},
    schedule::cron::parse_utc,
};
use skiff_core::session::SessionState;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Tone {
    Work,
    Ask,
    Done,
    Failed,
    Unsent,
}

pub(super) struct Mark {
    pub key: String,
    pub lane: String,
    pub from: Option<String>,
    pub start: f64,
    pub end: Option<f64>,
    pub row: usize,
    pub next: f64,
    pub tone: Tone,
    pub title: String,
    pub task: Row,
    pub result: bool,
}
impl Mark {
    pub fn overlaps(&self, a: f64, b: f64, now: f64) -> bool {
        self.start <= b && self.end.unwrap_or(now) >= a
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
    pub(super) fn recorder_rows(&self) -> Vec<Row> {
        let mut rows = self.mission_rows();
        if let Some(log) = &self.mission.rec.log {
            let ids: HashSet<_> = rows.iter().map(|r| r.uid.clone()).collect();
            rows.extend(log.tasks.iter().filter(|r| !ids.contains(&r.uid)).cloned());
        }
        rows.retain(|r| r.schedule.is_none() && !r.is_plan());
        rows
    }

    pub(super) fn recorder_marks(&self, lanes: &[Lane], rows: Vec<Row>, slack: f64) -> Vec<Mark> {
        let mut marks = Vec::new();
        let mut runs: HashMap<&str, Vec<_>> = HashMap::new();
        for l in lanes {
            for r in &l.runs {
                runs.entry(&r.id).or_default().push((l, r));
            }
        }
        let mut ends: HashMap<String, [Option<usize>; 3]> = HashMap::new();
        for r in rows {
            let Some(sent) = stamp(&r.sent_at) else {
                continue;
            };
            let end = r
                .closed_at
                .as_deref()
                .filter(|_| r.is_handoff())
                .or_else(|| (r.state == "done").then_some(r.updated_at.as_str()))
                .and_then(stamp)
                .map(|v| v.max(sent));
            let owner = format!("scope:{}", r.owner);
            let (lane, start) = if r.is_handoff() {
                (format!("scope:{}", r.project), sent)
            } else if r.elsewhere || (r.pane_id.is_none() && r.state == "pending") {
                (owner.clone(), sent)
            } else {
                let Some(list) = r.pane_id.as_deref().and_then(|id| runs.get(id)) else {
                    continue;
                };
                let at = if let Some(generation) = r.pane_gen {
                    list.iter()
                        .find(|(_, run)| run.generation == generation as f64)
                } else {
                    list.iter()
                        .rev()
                        .find(|(_, run)| run.generation <= sent)
                        .or(list.first())
                };
                let Some((l, run)) = at else { continue };
                (l.key.clone(), sent.max(run.start))
            };
            let pane = r
                .pane_id
                .as_deref()
                .filter(|_| !r.elsewhere)
                .and_then(|id| self.find(id))
                .map(|i| &self.screens[i].info);
            let tone = if r.outcome.as_deref() == Some("failed") {
                Tone::Failed
            } else if end.is_some() {
                Tone::Done
            } else if r.state == "pending" {
                Tone::Unsent
            } else if !r.elsewhere
                && pane.is_none_or(|s| r.interrupted_in(Some(s)) || s.state == SessionState::Done)
            {
                Tone::Done
            } else if r.state == "blocked" || pane.is_some_and(|s| s.state == SessionState::Waiting)
            {
                Tone::Ask
            } else {
                Tone::Work
            };
            let result = self.mission_result(&r.uid)
                || self
                    .mission
                    .rec
                    .log
                    .as_ref()
                    .is_some_and(|l| l.results.contains(&r.uid));
            marks.push(Mark {
                key: format!("t:{}", r.uid),
                from: (owner != lane).then_some(owner),
                lane,
                start,
                end,
                row: 0,
                next: f64::INFINITY,
                tone,
                title: Self::row_title(&r),
                task: r,
                result,
            });
        }
        marks.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.key.cmp(&b.key)));
        for i in 0..marks.len() {
            let m = &marks[i];
            let last = ends.entry(m.lane.clone()).or_default();
            let stop = |j: &Option<usize>| {
                j.map_or(f64::NEG_INFINITY, |j| marks[j].end.unwrap_or(f64::INFINITY))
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

    /// In a Host's context: opens a result that is on this computer.
    fn recorder_result(&mut self, uid: String, cx: &mut Context<Self>) {
        if self.remote() {
            return;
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
                .and_then(|l| l.live.clone())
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
        for (n, text, mark) in [
            (self.needs, "need you", 'w'),
            (self.failed, "failed", 'f'),
            (self.working, "working", 'r'),
            (self.done, "done", ' '),
        ] {
            if n > 0 {
                words.push((mark, format!("{n} {text}")))
            }
        }
        if self.waited >= MIN {
            words.push((' ', format!("waited {}", duration(self.waited))))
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
        for m in &self.marks {
            if m.start >= a
                && m.start <= b
                && let Some(k) = &m.from
            {
                sends.insert(k.as_str());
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
            let mut busy = sends.contains(l.key.as_str());
            let mut needs = false;
            let mut work = false;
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
                            sum.waited += (end.min(b) - p.at.max(a)).max(0.)
                        }
                    }
                    if r.end.is_none() && i + 1 == r.points.len() && l.live.is_some() {
                        busy = true;
                        needs |= wait;
                        work |= !wait;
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
                needs |= m.tone == Tone::Ask;
                work |= m.tone == Tone::Work;
                if let Some(end) = m.end {
                    if m.tone == Tone::Failed
                        && end >= first
                        && let Some(v) = level.get_mut(((end - first) / self.slice) as usize)
                    {
                        *v = 3
                    }
                    if end >= a && end <= b {
                        if m.tone == Tone::Failed {
                            sum.failed += 1
                        } else {
                            sum.done += 1
                        }
                    }
                }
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
