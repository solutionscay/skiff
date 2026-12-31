//! The run marks of a schedule row, and the window they show in. A mark is a
//! plain block: its fill and edge give its status. All times are Unix ms.
use crate::mission::recorder::DAY;
use skiff_client::schedule::{
    Summary,
    cron::{self, Cron},
};

/// A mark's least width in px.
pub(super) const LEAST: f32 = 8.;
/// The most due times one row computes: a week of runs each minute is more.
const MOST: usize = 4000;
/// How far the window moves from now, each way.
const REACH: f64 = 60. * DAY;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Scheduled,
    Running,
    Ran,
    Failed,
    Skipped,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Mark {
    pub kind: Kind,
    pub start: f64,
    /// The start again for a due time and a skipped run.
    pub end: f64,
}

/// A mark on the timeline, in px. `count`: the runs it stands for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Blk {
    pub kind: Kind,
    pub x0: f32,
    pub x1: f32,
    pub start: f64,
    pub end: f64,
    pub count: usize,
}

/// The window: 1d or 7d, with now at one third unless the person moved it.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(super) struct Win {
    pub week: bool,
    /// The start after a move. `None`: the window follows now.
    pub start: Option<f64>,
}

impl Win {
    pub fn len(self) -> f64 {
        if self.week { 7. * DAY } else { DAY }
    }

    pub fn range(self, now: f64) -> (f64, f64) {
        let start = self.start.unwrap_or(now - self.len() / 3.);
        (start, start + self.len())
    }

    /// The window moved by `part` of its length. Near its place around now, it follows again.
    pub fn pan(self, part: f64, now: f64) -> Win {
        let home = now - self.len() / 3.;
        let start = (self.range(now).0 + part * self.len()).clamp(home - REACH, home + REACH);
        Win {
            start: ((start - home).abs() > 0.02 * self.len()).then_some(start),
            ..self
        }
    }

    /// The other length, around the same time at one third.
    pub fn span(self, week: bool, now: f64) -> Win {
        let Some(start) = self.start else {
            return Win { week, start: None };
        };
        let third = start + self.len() / 3.;
        let next = Win { week, start: None };
        Win {
            week,
            start: Some(third - next.len() / 3.),
        }
        .pan(0., now)
    }
}

pub(super) fn ms(utc: &str) -> Option<f64> {
    cron::parse_utc(utc).map(|t| t as f64 * 1000.)
}

/// The runs the Ledger has, and the last skipped due time, oldest first.
/// An open run ends at now. A done run ends at the last change of its rows.
pub(super) fn past(s: &Summary, now: f64) -> Vec<Mark> {
    let mut out: Vec<Mark> = s
        .runs
        .iter()
        .filter_map(|r| {
            let start = ms(&r.row.sent_at)?;
            let (kind, end) = match r.status {
                "running" | "pending" => (Kind::Running, now),
                status => (
                    if status == "failed" {
                        Kind::Failed
                    } else {
                        Kind::Ran
                    },
                    r.kids
                        .iter()
                        .chain([&r.row])
                        .filter(|row| row.state == "done")
                        .filter_map(|row| ms(&row.updated_at))
                        .fold(start, f64::max),
                ),
            };
            Some(Mark {
                kind,
                start,
                end: end.max(start),
            })
        })
        .collect();
    if let Some(at) = s.schedule.last_skip_at.as_deref().and_then(ms) {
        out.push(Mark {
            kind: Kind::Skipped,
            start: at,
            end: at,
        });
    }
    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    out
}

/// The due times from `from` to `to`, in Unix seconds. `first`: the
/// scheduler's next run, which comes before any time the cron gives.
/// `most`: the runs left of a run limit.
pub(super) fn due(
    cron: &Cron,
    first: Option<i64>,
    from: i64,
    to: i64,
    most: Option<usize>,
) -> Vec<i64> {
    let most = most.unwrap_or(MOST).min(MOST);
    let mut out = Vec::new();
    let mut after = from - 1;
    if let Some(first) = first.filter(|t| *t >= from) {
        if first <= to && most > 0 {
            out.push(first);
        }
        after = first;
    }
    while out.len() < most {
        match cron.next_after(after) {
            Some(t) if t <= to => {
                out.push(t);
                after = t;
            }
            _ => break,
        }
    }
    out
}

/// The marks in px, oldest first, over a timeline `tw` wide. Marks of one
/// status that touch become one. A mark never covers the start of the next.
pub(super) fn blocks(marks: &[Mark], x: impl Fn(f64) -> f32, tw: f32) -> Vec<Blk> {
    let mut out: Vec<Blk> = Vec::new();
    for m in marks {
        let mut a = x(m.start);
        let b = x(m.end).max(a + LEAST);
        if b < 0. || a > tw {
            continue;
        }
        if let Some(last) = out.last_mut() {
            if last.kind == m.kind && a <= last.x1 + 1. {
                last.x1 = last.x1.max(b);
                last.end = last.end.max(m.end);
                last.count += 1;
                continue;
            }
            if a < last.x1 {
                last.x1 = a.max(last.x0 + 2.);
                a = last.x1;
            }
        }
        out.push(Blk {
            kind: m.kind,
            x0: a,
            x1: b.max(a + 2.),
            start: m.start,
            end: m.end,
            count: 1,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn now_is_at_one_third_and_a_move_back_to_it_follows_again() {
        let now = 90. * DAY;
        let w = Win::default();
        let (a, b) = w.range(now);
        assert_eq!((now - a) * 2., b - now);
        let moved = w.pan(0.5, now);
        assert!(moved.start.is_some());
        assert_eq!(moved.pan(-0.5, now).start, None);
    }

    #[test]
    fn the_scheduler_next_run_comes_first_and_a_run_limit_ends_the_list() {
        let cron = Cron::parse("0 * * * *").unwrap();
        let from = 1_800_000_000;
        let first = from + 90;
        let got = due(&cron, Some(first), from, from + 4 * 3600, None);
        assert_eq!(got[0], first);
        assert_eq!(got[1..], cron.next_runs(first, got.len() - 1));
        assert!(got.len() >= 4 && got.iter().all(|t| *t <= from + 4 * 3600));
        assert_eq!(
            due(&cron, Some(first), from, from + 4 * 3600, Some(2)).len(),
            2
        );
    }

    #[test]
    fn dense_runs_of_one_status_become_one_mark_and_a_failed_run_stays() {
        let run = |kind, at: f64| Mark {
            kind,
            start: at,
            end: at,
        };
        let marks = [
            run(Kind::Ran, 0.),
            run(Kind::Ran, 2.),
            run(Kind::Failed, 4.),
            run(Kind::Ran, 100.),
        ];
        let got = blocks(&marks, |ms| ms as f32, 400.);
        assert_eq!(got.len(), 3);
        assert_eq!((got[0].kind, got[0].count, got[0].x1), (Kind::Ran, 2, 4.));
        assert_eq!((got[1].kind, got[1].x0), (Kind::Failed, 4.));
        assert_eq!(got[2].count, 1);
    }
}
