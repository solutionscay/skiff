//! What the Ledger shows: where each task stands, the items of a view, their
//! sections and counts, as `workspace/ledgerModel.ts` of the desktop app
//! works them out. It reads the rows, the sessions and the view, and draws
//! nothing.
use crate::i18n;
use std::collections::{HashMap, HashSet};

use skiff_client::ledger::{self, Row};
use skiff_core::session::{SessionInfo, SessionState};

/// Where a task stands, from its row and its pane.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum St {
    Pending,
    Sent,
    Approval,
    Blocked,
    Interrupted,
    Gone,
    Exited,
    Done,
}

/// The order of the needs, most urgent first: a plan shows the first its tasks have.
const URGENT: [St; 5] = [
    St::Approval,
    St::Blocked,
    St::Interrupted,
    St::Gone,
    St::Exited,
];

/// Finished keeps this many items. A plan counts as one.
const KEEP: usize = 100;

impl St {
    /// The word of a state that needs the person. It takes the pane name's place.
    pub fn need(self) -> Option<&'static str> {
        Some(match self {
            St::Approval => i18n::tr("ledger.needApproval"),
            St::Blocked => i18n::tr("ledger.needBlocked"),
            St::Interrupted => i18n::tr("ledger.needRestarted"),
            St::Gone => i18n::tr("ledger.needGone"),
            St::Exited => i18n::tr("ledger.needExited"),
            _ => return None,
        })
    }

    /// The order in Open: needs the person, then done, then the rest.
    fn rank(self) -> u8 {
        match self {
            _ if self.need().is_some() => 0,
            St::Done => 1,
            _ => 2,
        }
    }
}

/// A task as the panel shows it.
pub struct Look {
    /// Its row, by its place in the rows.
    pub row: usize,
    pub st: St,
    /// Its pane, when a session has its id.
    pub pane: Option<String>,
    /// The pane name, or what stands for it.
    pub place: String,
    /// A hand-off's tasks: the project Skipper's rows under it.
    pub kids: Vec<Look>,
}

impl Look {
    /// The task's pane is live, so a click can open it.
    pub fn opens(&self) -> bool {
        self.pane.is_some() && self.st != St::Gone
    }
}

/// An item of the list: a task, or a plan with its tasks.
pub struct Unit {
    pub row: usize,
    pub st: St,
    /// A task's own look. `None`: a plan.
    pub look: Option<Look>,
    pub kids: Vec<Look>,
    /// When the work was closed. `None`: its bucket is not finished.
    pub closed: Option<String>,
    /// An agent is on one of its tasks now.
    pub working: bool,
}

/// What the model reads.
pub struct Input<'a> {
    /// The panel's rows, each with its bucket.
    pub rows: &'a [Row],
    pub sessions: &'a HashMap<&'a str, &'a SessionInfo>,
    /// The name of a session's pane.
    pub title: &'a dyn Fn(&SessionInfo) -> String,
    pub skipper_word: &'a str,
    /// The projects of the open workspace. `None`: every project shows.
    pub scope: Option<&'a HashSet<String>>,
    /// Each project's name and fleet.
    pub projects: &'a [(String, Option<String>)],
}

/// The fleet of a `fleet:<name>` scope.
pub fn scope_fleet(scope: &str) -> Option<&str> {
    scope.strip_prefix("fleet:")
}

/// A scope as a person reads it: the fleet's name, or the project's.
pub fn scope_name(scope: &str) -> &str {
    scope_fleet(scope).unwrap_or(scope)
}

/// The title Skipper gave the row, else the first sentence of the task
/// text: it ends at the first ". ", "; " or line break outside parentheses,
/// and is cut at a space before 80 characters.
pub fn title_of(r: &Row) -> String {
    if let Some(t) = r.title.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        return t.to_owned();
    }
    let text: Vec<char> = r.task.trim().chars().collect();
    let mut depth = 0u32;
    let mut end = text.len();
    for (i, &c) in text.iter().enumerate() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            '\n' => {
                end = i;
                break;
            }
            '.' | ';' if depth == 0 && text.get(i + 1).is_none_or(|n| *n == ' ') => {
                end = i;
                break;
            }
            _ => {}
        }
    }
    let s: String = text[..end].iter().collect();
    let s = s.trim();
    if s.chars().count() <= 80 {
        return s.to_owned();
    }
    let head: String = s.chars().take(80).collect();
    match head.rfind(' ') {
        Some(cut) if cut > 0 => head[..cut].to_owned(),
        _ => head,
    }
}

/// The rows by uid, and each head's rows under it.
pub struct Index<'a> {
    pub by_uid: HashMap<&'a str, usize>,
    children: HashMap<&'a str, Vec<usize>>,
}

impl<'a> Index<'a> {
    pub fn new(rows: &'a [Row]) -> Self {
        let mut by_uid = HashMap::new();
        let mut children: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, r) in rows.iter().enumerate() {
            by_uid.insert(r.uid.as_str(), i);
            if let Some(p) = r.parent.as_deref() {
                children.entry(p).or_default().push(i);
            }
        }
        Self { by_uid, children }
    }

    fn kids(&self, uid: &str) -> &[usize] {
        self.children.get(uid).map_or(&[], Vec::as_slice)
    }
}

impl Input<'_> {
    pub(super) fn look(&self, i: usize) -> Look {
        let r = &self.rows[i];
        let s = r
            .pane_id
            .as_deref()
            .and_then(|p| self.sessions.get(p).copied());
        // A hand-off's pane is the project Skipper.
        let place = if r.is_handoff() {
            format!("{} {}", scope_name(&r.project), self.skipper_word)
        } else if let Some(s) = s {
            (self.title)(s)
        } else {
            r.pane_id
                .as_deref()
                .map(|p| p.chars().take(8).collect())
                .unwrap_or_default()
        };
        let look = |st: St| Look {
            row: i,
            st,
            pane: s.map(|s| s.id.clone()),
            place: place.clone(),
            kids: Vec::new(),
        };
        if r.elsewhere {
            let st = match r.state.as_str() {
                "done" => St::Done,
                "pending" => St::Pending,
                _ => St::Sent,
            };
            return Look {
                pane: None,
                place: i18n::tr("ledger.elsewhere").into(),
                ..look(st)
            };
        }
        // Done because the pane went: it has no result to show for it.
        if r.state == "done" {
            return look(if r.gone_at.is_some() {
                St::Gone
            } else {
                St::Done
            });
        }
        // Not sent yet: no agent was on it, so a pane that went takes nothing from it.
        if r.state == "pending" {
            return look(St::Pending);
        }
        let Some(s) = s else { return look(St::Gone) };
        let restarted =
            r.pane_gen.is_some() && ledger::r#gen(s).is_some_and(|g| Some(g) != r.pane_gen);
        if restarted {
            return look(St::Interrupted);
        }
        if r.state == "blocked" {
            return look(St::Blocked);
        }
        look(match s.state {
            SessionState::Waiting => St::Approval,
            SessionState::Done => St::Exited,
            _ => St::Sent,
        })
    }

    /// The stamp a unit files by: its work head's `closed_at` once the row's bucket is finished.
    fn closed_of(&self, ix: &Index, i: usize) -> Option<String> {
        let r = &self.rows[i];
        if r.bucket != Some(ledger::FINISHED) {
            return None;
        }
        let mut at = r;
        // Two steps at most: plan, hand-off, task.
        for _ in 0..3 {
            match at.parent.as_deref().and_then(|p| ix.by_uid.get(p)) {
                Some(&p) => at = &self.rows[p],
                None => break,
            }
        }
        Some(at.closed_at.clone().unwrap_or_else(|| r.updated_at.clone()))
    }

    fn fleet_has(&self, fleet: &str, project: &str) -> bool {
        self.projects
            .iter()
            .any(|(name, f)| name == project && f.as_deref() == Some(fleet))
    }

    /// The row shows in the view: no workspace or All work, its project in
    /// the workspace, or no project. With `project`, only that project's
    /// rows. A fleet shows its Skipper's rows, the hand-offs to it, and
    /// every row of its projects.
    fn in_view(&self, r: &Row, project: Option<&str>) -> bool {
        if let Some(p) = project {
            return match scope_fleet(p) {
                Some(fleet) => r.project == p || r.owner == p || self.fleet_has(fleet, &r.project),
                None => r.project == p,
            };
        }
        let Some(scope) = self.scope else { return true };
        match scope_fleet(&r.project) {
            Some(fleet) => self
                .projects
                .iter()
                .any(|(name, f)| f.as_deref() == Some(fleet) && scope.contains(name)),
            None => r.project.is_empty() || scope.contains(&r.project),
        }
    }

    /// A hand-off with its tasks under it. Each task shows by the view.
    fn handoff(&self, ix: &Index, i: usize, project: Option<&str>) -> Look {
        let mut l = self.look(i);
        l.kids = ix
            .kids(&self.rows[i].uid)
            .iter()
            .filter(|&&k| self.in_view(&self.rows[k], project))
            .map(|&k| self.look(k))
            .collect();
        l
    }

    /// Every item the view shows, in ledger order. `project`: only its rows.
    pub fn units(&self, ix: &Index, project: Option<&str>) -> Vec<Unit> {
        let heads: HashSet<&str> = self
            .rows
            .iter()
            .filter(|r| r.is_plan() || r.is_handoff())
            .map(|r| r.uid.as_str())
            .collect();
        let mut out = Vec::new();
        for (i, r) in self.rows.iter().enumerate() {
            if r.is_plan() {
                // Each task shows by its own project. The plan heads the ones
                // that show. A hand-off shows when it or one of its tasks does.
                let kids: Vec<Look> = ix
                    .kids(&r.uid)
                    .iter()
                    .filter(|&&k| !self.rows[k].is_plan())
                    .filter_map(|&k| {
                        let row = &self.rows[k];
                        let shows = self.in_view(row, project);
                        if row.is_handoff() {
                            let l = self.handoff(ix, k, project);
                            (shows || !l.kids.is_empty()).then_some(l)
                        } else {
                            shows.then(|| self.look(k))
                        }
                    })
                    .collect();
                if kids.is_empty() {
                    if !self.in_view(r, None) {
                        continue;
                    }
                    // A heading with no visible task keeps its own state.
                    let st = match r.state.as_str() {
                        "done" => St::Done,
                        "pending" => St::Pending,
                        "blocked" => St::Blocked,
                        _ => St::Sent,
                    };
                    out.push(Unit {
                        row: i,
                        st,
                        look: None,
                        kids,
                        closed: self.closed_of(ix, i),
                        working: false,
                    });
                    continue;
                }
                let every: Vec<St> = kids.iter().flat_map(flat).map(|l| l.st).collect();
                out.push(Unit {
                    row: i,
                    st: plan_state(&every),
                    look: None,
                    closed: self.closed_of(ix, i),
                    working: every.contains(&St::Sent),
                    kids,
                });
            } else if !r.parent.as_deref().is_some_and(|p| heads.contains(p)) {
                // A hand-off in a plan, and a row under a hand-off, show under their head.
                let l = if r.is_handoff() {
                    self.handoff(ix, i, project)
                } else {
                    self.look(i)
                };
                if !self.in_view(r, project) && l.kids.is_empty() {
                    continue;
                }
                let working = flat(&l).any(|k| k.st == St::Sent);
                out.push(Unit {
                    row: i,
                    st: l.st,
                    closed: self.closed_of(ix, i),
                    working,
                    look: Some(l),
                    kids: Vec::new(),
                });
            }
        }
        out
    }
}

/// A look and its hand-off's tasks.
pub fn flat(l: &Look) -> impl Iterator<Item = &Look> {
    std::iter::once(l).chain(l.kids.iter())
}

/// A plan's state from its tasks: the most urgent need shows.
fn plan_state(kids: &[St]) -> St {
    if let Some(st) = URGENT.iter().find(|st| kids.contains(st)) {
        return *st;
    }
    if kids.iter().all(|k| *k == St::Done) {
        St::Done
    } else if kids.iter().all(|k| *k == St::Pending) {
        St::Pending
    } else {
        St::Sent
    }
}

/// The three sections.
pub struct Sections<'a> {
    pub working: Vec<&'a Unit>,
    pub open: Vec<&'a Unit>,
    pub finished: Vec<&'a Unit>,
}

/// Working and Open in send order, Open by its rank first; Finished newest
/// closed first, the last [`KEEP`].
pub fn sections<'a>(us: &'a [Unit], rows: &[Row]) -> Sections<'a> {
    let working = us
        .iter()
        .filter(|u| u.closed.is_none() && u.working)
        .collect();
    let mut open: Vec<&Unit> = us
        .iter()
        .filter(|u| u.closed.is_none() && !u.working)
        .collect();
    open.sort_by_key(|u| (u.st.rank(), rows[u.row].id));
    let mut finished: Vec<&Unit> = us.iter().filter(|u| u.closed.is_some()).collect();
    finished.sort_by(|a, b| {
        b.closed
            .cmp(&a.closed)
            .then(rows[b.row].id.cmp(&rows[a.row].id))
    });
    finished.truncate(KEEP);
    Sections {
        working,
        open,
        finished,
    }
}

/// Every task of work not closed, hand-offs' tasks included.
pub fn open_looks(us: &[Unit]) -> impl Iterator<Item = &Look> {
    us.iter()
        .filter(|u| u.closed.is_none())
        .flat_map(|u| u.look.iter().chain(u.kids.iter()))
        .flat_map(flat)
}

/// The tasks of work not closed that need the person.
pub fn needing(us: &[Unit]) -> usize {
    open_looks(us).filter(|l| l.st.need().is_some()).count()
}

/// What a click or an icon on a task opens.
#[derive(Clone, PartialEq, Debug)]
pub enum Target {
    /// A live pane, by its session.
    Pane(String),
    /// The result of the row with this uid.
    Result(String),
    /// The Skipper that owns the row, by the owner: `grand` or a scope.
    Skipper(String),
}

/// A task's click and icon. Running, approval, blocked, pending, exited:
/// the click opens the pane. Restarted: the pane, and a result icon when
/// the file exists. Gone: the result, else its owning Skipper. Done: the
/// result, with a pane icon. Finished: the pane while it runs, with a
/// result icon; else the result.
pub fn task_targets(
    l: &Look,
    r: &Row,
    result: bool,
    fin: bool,
) -> (Option<Target>, Option<Target>) {
    let res = result.then(|| Target::Result(r.uid.clone()));
    let pane = l
        .opens()
        .then(|| l.pane.clone().map(Target::Pane))
        .flatten();
    if fin {
        return match pane {
            Some(p) => (Some(p), res),
            None => (res, None),
        };
    }
    match l.st {
        St::Done => (res, pane),
        St::Gone => (res.or_else(|| Some(Target::Skipper(r.owner.clone()))), None),
        St::Interrupted => (pane, res),
        _ => (pane, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: i64, uid: &str, kind: &str, parent: Option<&str>, state: &str) -> Row {
        Row {
            id,
            uid: uid.into(),
            kind: kind.into(),
            parent: parent.map(str::to_owned),
            pane_id: None,
            pane_gen: None,
            project: String::new(),
            task: format!("Task {uid}. More words"),
            sent_at: String::new(),
            state: state.into(),
            result_path: None,
            reference: None,
            updated_at: "2026-01-01T00:00:00Z".into(),
            task_type: None,
            socket: None,
            reported_at: None,
            title: None,
            closed_at: None,
            gone_at: None,
            owner: "grand".into(),
            work_dir: None,
            flushed_at: None,
            outcome: None,
            expects: None,
            commit_ref: None,
            schedule: None,
            bucket: Some(ledger::OPEN),
            agent_on: false,
            elsewhere: false,
            live: None,
            interrupted: None,
        }
    }

    /// A plan heads its tasks and shows the most urgent need; a sent task
    /// with no pane is gone; closed work files under Finished.
    #[test]
    fn a_plan_shows_its_most_urgent_need_and_closed_work_is_finished() {
        let mut rows = vec![
            row(1, "aaaa0001", "plan", None, "sent"),
            row(2, "aaaa0002", "task", Some("aaaa0001"), "done"),
            row(3, "aaaa0003", "task", Some("aaaa0001"), "sent"),
            row(4, "aaaa0004", "task", None, "done"),
        ];
        rows[2].pane_id = Some("gone-pane".into());
        rows[3].bucket = Some(ledger::FINISHED);
        rows[3].closed_at = Some("2026-01-02T00:00:00Z".into());
        let sessions = HashMap::new();
        let input = Input {
            rows: &rows,
            sessions: &sessions,
            title: &|_| String::new(),
            skipper_word: "Skipper",
            scope: None,
            projects: &[],
        };
        let ix = Index::new(&rows);
        let us = input.units(&ix, None);
        assert_eq!(us.len(), 2);
        assert_eq!((us[0].st, us[0].kids.len()), (St::Gone, 2));
        let x = sections(&us, &rows);
        assert_eq!((x.working.len(), x.open.len(), x.finished.len()), (0, 1, 1));
        assert_eq!(needing(&us), 1);
        assert_eq!(title_of(&rows[1]), "Task aaaa0002");
    }
}
