//! The watcher's rules: the facts that are true now, by owner, read from the ledger and the session list; and what one run remembers.
use super::model::{pane, skipper_line, tasks, Fact, Now};
use super::{log, HELD_AFTER, LEDGER_FAILS};
use crate::ledger::outbox::{after_prompt_key, pending_key, turn_key};
use crate::{ledger, resolve};
use anyhow::Result;
use skiff_client::Client;
use skiff_core::protocol::{Request, Response};
use skiff_core::session::{now_ms, SessionInfo, SessionState, WatchFailure, WatchOverdue};
use std::collections::HashSet;
use std::path::Path;

/// What one run remembers for one Skipper. None of it decides what is
/// told: the outbox does, in the ledger. A restart loses only the hold's
/// start, the one-time lines of a run, and a prompt seen before it.
#[derive(Default)]
pub(super) struct Watcher {
    /// The agent's full session id, once resolved.
    pub(super) skipper: Option<String>,
    /// The failure to show in the app, sent with `Watching`.
    pub(super) failure: Option<WatchFailure>,
    pub(super) overdue: Option<WatchOverdue>,
    /// Failed ledger reads in a row.
    bad_reads: u32,
    /// The live panes with an open task, from the last good ledger read.
    /// `None` before the first one.
    pub(super) follows: Option<Vec<String>>,
    /// What this connection registered last. `None`: nothing yet.
    pub(super) sent: Option<(Option<WatchFailure>, Option<Vec<String>>, Option<WatchOverdue>)>,
    /// skiffd refused `Watching` on this connection: it is older than 27.
    pub(super) unregistered: bool,
    /// What the log last said of tasks on other sockets.
    pub(super) elsewhere: String,
    /// The done tasks not reported were counted in this run.
    pub(super) counted: bool,
    /// A fleet Skipper's projects, as last read. `None` before the first
    /// read, and for any other Skipper.
    pub(super) fleet: Option<Vec<String>>,
    /// The Skipper heard in this run that the session list has a gap.
    pub(super) told_gap: bool,
    /// Why the rows that wait cannot go, and since when (Unix ms). `None`:
    /// nothing waits, or the agent can take a message.
    pub(super) hold: Option<(String, u64)>,
    /// The panes this run saw at a prompt and not at work since. A pane
    /// that goes idle from a prompt is told, though no turn ended.
    waited: HashSet<String>,
    /// The panes whose wait the person was notified of, until it ends.
    pub(super) notified: HashSet<String>,
}

impl Watcher {
    /// Notes that the fleet `fleet` has `now` for projects. A change since
    /// the last read gives the line to tell, and the caller writes
    /// `SKIPPER.md` again.
    pub(super) fn fleet_is(&mut self, fleet: &str, now: Vec<String>) -> Option<String> {
        let old = self.fleet.replace(now.clone())?;
        (old != now).then(|| fleet_line(fleet, &old, &now))
    }

    /// The line for the done tasks not yet reported, once per run. `None`
    /// when it was given, or with none.
    pub(super) fn count_unreported(&mut self, n: usize) -> Option<String> {
        if std::mem::replace(&mut self.counted, true) || n == 0 {
            return None;
        }
        let tasks = if n == 1 { "task" } else { "tasks" };
        Some(format!("{n} done {tasks} not reported: skiff ledger ls --unreported"))
    }
}

/// The line for a fleet that changed: who joined, who left.
fn fleet_line(fleet: &str, old: &[String], now: &[String]) -> String {
    let joined: Vec<&str> = now.iter().filter(|p| !old.contains(p)).map(String::as_str).collect();
    let left: Vec<&str> = old.iter().filter(|p| !now.contains(p)).map(String::as_str).collect();
    let mut parts = Vec::new();
    if !joined.is_empty() {
        parts.push(format!("{} joined", joined.join(", ")));
    }
    if !left.is_empty() {
        parts.push(format!("{} left", left.join(", ")));
    }
    format!("{fleet} changed: {}. Read SKIPPER.md again.", parts.join(", "))
}

/// A task in a plan ended: it is `done` or `blocked`, or it is `sent` and
/// its pane ended its turn, exited, restarted or is gone. A pending task, a
/// pane that works or waits, a hand-off not done and a task on another
/// daemon still run. `r.elsewhere` marks a task on another daemon.
/// [`waiting`] tells apart a task that waits for the person.
pub(super) fn ended(r: &ledger::Row, all: &[SessionInfo]) -> bool {
    match r.state.as_str() {
        "done" | "blocked" => true,
        "sent" if !r.is_handoff() && !r.elsewhere => {
            let s = r.pane_id.as_deref().and_then(|p| resolve::session(all, p).ok());
            r.interrupted_in(s) || !matches!(Now::of(s), Now::Working | Now::Waiting)
        }
        _ => false,
    }
}

/// A `sent` task of a plan whose pane waits for the person: a question, an
/// approval or a bell. A hand-off waits when its Skipper waits. It does not
/// hold the plan: only the person moves it on.
pub(super) fn waiting(r: &ledger::Row, all: &[SessionInfo]) -> bool {
    if r.state != "sent" || r.elsewhere {
        return false;
    }
    let s = r.pane_id.as_deref().and_then(|p| resolve::session(all, p).ok());
    (r.is_handoff() || !r.interrupted_in(s)) && Now::of(s) == Now::Waiting
}

/// The plan of the pane `g`: the one plan that holds all its open tasks,
/// when each is `sent`. A pending or blocked task, or a task with no plan,
/// keeps the pane's lines its own.
fn plan_of(g: &Group, tasks: &[ledger::Row], plans: &HashSet<&str>) -> Option<String> {
    let mut rows = tasks.iter().filter(|t| g.open.contains(&t.uid));
    let first = rows.next()?;
    let plan = first.parent.as_deref().filter(|p| plans.contains(p))?;
    (first.state == "sent" && rows.all(|t| t.state == "sent" && t.parent.as_deref() == Some(plan))).then(|| plan.to_string())
}

/// How far a plan is: its tasks that ended, of its tasks neither pending
/// nor waiting, its pending uids and its waiting uids, oldest first.
pub(super) type Plan = (usize, usize, Vec<String>, Vec<String>);

/// The line for a plan whose tasks all ended, but the pending and the
/// waiting ones, with the panes whose idle facts it carries.
fn plan_line(plan: &str, (ended, total, pending, waiting): &Plan, panes: &[String]) -> String {
    // A waiting task was sent: it counts in the sent tasks, not as ended.
    let total = total + waiting.len();
    let tasks = if total == 1 { "task" } else { "tasks" };
    let seen = if panes.len() == 1 { "mark its pane seen" } else { "mark each pane seen" };
    if pending.is_empty() && waiting.is_empty() {
        return format!(
            "plan {plan}: {ended} of {total} {tasks} ended: {}. Read the results, {seen} and set each task done, then run skiff ledger report {plan}.",
            panes.join(", ")
        );
    }
    // The report waits for the pending and the waiting tasks: the plan fact comes again.
    let mut rest = String::new();
    if !waiting.is_empty() {
        rest += &format!("; {} waiting: {}", waiting.len(), waiting.join(", "));
    }
    if !pending.is_empty() {
        rest += &format!("; {} pending: {}", pending.len(), pending.join(", "));
    }
    let wait = if waiting.is_empty() { "" } else if waiting.len() == 1 { " Tell the person the waiting task needs them." } else { " Tell the person the waiting tasks need them." };
    let send = if pending.is_empty() { "" } else { " Send each pending task when it is ready." };
    format!("plan {plan}: {ended} of {total} sent {tasks} ended: {}{rest}. Read the results, {seen} and set each ended task done.{wait}{send}", panes.join(", "))
}

/// The open tasks whose panes are on `here`, and a log line for the others.
/// A pane id names a pane only on its own daemon: a task on another socket
/// is never gone from here, and never reassigned from here.
pub(super) fn on_socket(tasks: Vec<ledger::Row>, here: &Path) -> (Vec<ledger::Row>, String) {
    let (others, mine): (Vec<_>, Vec<_>) = tasks.into_iter().partition(|t| t.socket_other_than(here).is_some());
    let mut by: Vec<(String, Vec<&str>)> = Vec::new();
    for t in &others {
        let s = t.socket.clone().unwrap_or_default();
        match by.iter_mut().find(|(k, _)| *k == s) {
            Some((_, uids)) => uids.push(&t.uid),
            None => by.push((s, vec![&t.uid])),
        }
    }
    let line = by.iter().map(|(s, uids)| format!("tasks {} belong to {s}; not followed here", uids.join(", "))).collect::<Vec<_>>().join("; ");
    (mine, line)
}

/// The notice for a Skipper that started again: its open work, from the
/// rows this step read, and how many other notices are open. `tasks`: its
/// open rows on this daemon. `handed`: the hand-offs their Skippers
/// reported, which it has not reported to the person. `None`: nothing is
/// open, so there is nothing to tell.
pub(super) fn recovery_text(tasks: &[ledger::Row], handed: &[ledger::Row], all: &[SessionInfo], notices: usize) -> Option<String> {
    let mut items: Vec<String> = Vec::new();
    for t in tasks.iter().filter(|t| matches!(t.state.as_str(), "sent" | "blocked")) {
        let s = t.pane_id.as_deref().and_then(|p| resolve::session(all, p).ok());
        let pane_now = match (s, Now::of(s)) {
            (_, Now::Gone) => "its pane is gone".to_string(),
            (Some(s), now) => {
                let does = match now {
                    Now::Working => "works",
                    Now::Waiting => "waits for the person",
                    Now::Idle => "is idle",
                    Now::Exit | Now::Gone => "exited",
                };
                format!("{} {does}", pane(&resolve::display_name(s), &s.id))
            }
            (None, _) => "its pane is gone".to_string(),
        };
        let what = if t.is_handoff() { "hand-off" } else { "task" };
        let plan = t.parent.as_deref().map(|p| format!(" in {p}")).unwrap_or_default();
        items.push(format!("{what} {}{plan} is {}: {pane_now}", t.uid, t.state));
    }
    for h in handed {
        items.push(format!("hand-off {} is done and not reported", h.uid));
    }
    if items.is_empty() && notices == 0 {
        return None;
    }
    let mut text = String::from("This session started again, and what it knew is gone.");
    if !items.is_empty() {
        text.push_str(&format!(" Open work: {}. Read each row with skiff ledger show.", items.join("; ")));
    }
    if notices > 0 {
        let n = if notices == 1 { "1 other notice is open".to_string() } else { format!("{notices} other notices are open") };
        text.push_str(&format!(" {n}: run skiff inbox."));
    }
    text.push_str(" Then run skiff inbox ack with the id of this notice.");
    Some(text)
}

/// The rows a Skipper hears of. `quiet`: the agent steps of schedules that
/// do not report to Admiral. Such a step tells nothing while it goes well:
/// not that it waits to be sent, not that its pane is idle after its turn,
/// and not that a Skipper finished its hand-off. The scheduler closes it
/// reported. A step whose pane exited, restarted, failed its turn, is gone or
/// waits for the person is told as any other, and so is a hand-off that
/// ended badly.
pub(super) fn heard(tasks: &[ledger::Row], handed: &[ledger::Row], quiet: &HashSet<String>, all: &[SessionInfo]) -> (Vec<ledger::Row>, Vec<ledger::Row>) {
    let calm = |t: &ledger::Row| match t.state.as_str() {
        "pending" => true,
        "sent" if !t.is_handoff() => {
            let s = t.pane_id.as_deref().and_then(|p| resolve::session(all, p).ok());
            s.is_some_and(|s| {
                let failed = s.turn.end.as_deref() == Some("error") || s.program_status.as_ref().is_some_and(|p| p.state == "error");
                !t.interrupted_in(Some(s)) && Now::of(Some(s)) == Now::Idle && !failed
            })
        }
        _ => false,
    };
    (
        tasks.iter().filter(|t| !(quiet.contains(&t.uid) && calm(t))).cloned().collect(),
        handed.iter().filter(|h| !(quiet.contains(&h.uid) && !h.ended_badly())).cloned().collect(),
    )
}

/// What came of a message typed into the agent's pane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Delivery {
    /// A turn started: the agent took it.
    Taken,
    /// skiffd typed nothing: the person typed after the check, or the
    /// agent's state changed. The rows wait.
    Refused,
    /// Typed and Enter pressed, but no turn started in time. The message
    /// can be in the agent's input box, or the agent took it late.
    NoTurn,
    /// The paste did not show on the agent's screen, and Enter was not
    /// pressed. The rows wait, and go again when the pane is handled.
    Unseen,
}

/// What to log of a delivery.
pub(super) fn report(d: Delivery, line: &str) -> String {
    let line = line.replace('\n', " ");
    match d {
        Delivery::Refused => format!("held: skiffd refused the message: {line}"),
        Delivery::Taken => format!("woke the agent: {line}"),
        Delivery::NoTurn => format!("undelivered: no turn started; the message can be in the agent's input box: {line}"),
        Delivery::Unseen => format!("undelivered: the paste did not show; Enter was not pressed, and the rows wait: {line}"),
    }
}

/// The open rows that name one live pane, or one pane that no session
/// resolves to.
pub(super) struct Group<'a> {
    /// The resolved session id, else the ledger's pane value.
    key: String,
    pub(super) s: Option<&'a SessionInfo>,
    /// Its pending uids, oldest first.
    pub(super) pending: Vec<String>,
    /// All its open uids, oldest first: what a gone pane leaves open.
    pub(super) open: Vec<String>,
    /// The scope of the project or fleet Skipper whose live pane holds
    /// hand-offs at work (`sent` or `blocked`). Only its exit and its
    /// restart are told: a Skipper ends many turns while it coordinates.
    pub(super) skipper: Option<String>,
    /// Those hand-offs, oldest first.
    pub(super) handoffs: Vec<String>,
    /// One of its open tasks is `sent`.
    pub(super) sent: bool,
    /// One of them was sent before the pane restarted.
    pub(super) restarted: bool,
}

/// The open rows by pane, and the interrupted tasks apart. Rows that resolve
/// to one session (a full id and an imported prefix) make one group. The
/// coordinators' own panes are skipped, but for their hand-offs: a pending
/// one is named by the Skipper's idle pane, and one at work makes the pane
/// a Skipper group, which tells its exit and its restart.
pub(super) fn group<'a>(tasks: &'a [ledger::Row], all: &'a [SessionInfo], coordinators: &[&str]) -> (Vec<Group<'a>>, Vec<(&'a str, &'a SessionInfo)>) {
    let (mut groups, mut interrupted) = (Vec::<Group>::new(), Vec::new());
    for t in tasks {
        let Some(pane) = t.pane_id.as_deref() else { continue };
        let s = resolve::session(all, pane).ok();
        if s.is_some_and(|s| coordinators.contains(&s.id.as_str())) && !t.is_handoff() {
            continue;
        }
        // A gone Skipper is told as any gone pane: the close path follows.
        let at_work = s.is_some() && t.is_handoff() && matches!(t.state.as_str(), "sent" | "blocked");
        if !at_work {
            if let Some(s) = s.filter(|s| t.interrupted_in(Some(s))) {
                interrupted.push((t.uid.as_str(), s));
                continue;
            }
        }
        let key = s.map_or(pane, |s| s.id.as_str());
        let i = match groups.iter().position(|g| g.key == key) {
            Some(i) => i,
            None => {
                groups.push(Group { key: key.to_string(), s, pending: Vec::new(), open: Vec::new(), skipper: None, handoffs: Vec::new(), sent: false, restarted: false });
                groups.len() - 1
            }
        };
        let g = &mut groups[i];
        if at_work {
            g.skipper = Some(t.project.clone());
            g.handoffs.push(t.uid.clone());
            g.restarted |= t.interrupted_in(s);
        }
        if t.state == "pending" {
            g.pending.push(t.uid.clone());
        }
        g.sent |= t.state == "sent";
        g.open.push(t.uid.clone());
    }
    (groups, interrupted)
}

/// The live panes the groups follow, sorted: what the app shows as work to
/// watch. A gone pane and an interrupted task are told once, not followed.
pub(super) fn follows(groups: &[Group]) -> Vec<String> {
    // A Skipper's pane is no task pane: its hand-off is followed by its row.
    let mut ids: Vec<String> = groups.iter().filter(|g| g.skipper.is_none()).filter_map(|g| g.s.map(|s| s.id.clone())).collect();
    ids.sort_unstable();
    ids
}

/// One read of the facts for one Skipper.
#[derive(Default)]
pub(super) struct Facts {
    /// The facts that are true now. One not in the outbox yet is added.
    pub(super) tell: Vec<Fact>,
    /// Keys of facts that cannot be read now and may still be true.
    pub(super) keep: HashSet<String>,
    /// Work resumed. Close the idle notice but remember the turn so a
    /// background shell going quiet cannot announce the same turn again.
    pub(super) retired: HashSet<String>,
    /// The panes that wait for the person: id and name. The person is
    /// notified; the agent gets nothing.
    pub(super) waits: Vec<(String, String)>,
}

impl Watcher {
    /// The facts for `owner`'s Skipper, from one read of the ledger and the
    /// session list. `tasks`: its open rows on this daemon. `gone`: its
    /// tasks skiff closed for a gone pane, not reported. `handed`: the
    /// hand-offs project Skippers reported (the grand Skipper only).
    /// `plan_rows`: its tasks of the plans not closed. `ready`: its open
    /// hand-offs whose tasks are all done.
    ///
    /// - A pane that is idle after turn N of generation G is told once for
    ///   that turn. skiffd counts the turns, so no event is needed and none
    ///   can be lost; a pane the person already looked at is still told.
    /// - An idle pane with a pending task is told once per turn, with the
    ///   oldest pending uid, in place of the plain idle fact.
    /// - A pane whose open tasks are all `sent` in one plan gives no fact
    ///   of its own: the plan gives one, when every such task ended.
    /// - A pane that waits is told to the person, not the agent. A pane
    ///   that goes idle from a prompt is told once, though no turn ended.
    /// - A Skipper's own pane tells only its exit, its restart and its wait.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn facts(
        &mut self,
        tasks_: &[ledger::Row],
        gone: &[ledger::Row],
        handed: &[ledger::Row],
        plan_rows: &[ledger::Row],
        ready: &[ledger::Ready],
        all: &[SessionInfo],
        coordinators: &[&str],
    ) -> Facts {
        let mut f = Facts::default();
        let (groups, interrupted) = group(tasks_, all, coordinators);
        self.follows = Some(follows(&groups));
        for (uid, s) in &interrupted {
            let key = format!("restarted:{uid}:{}", s.generation().unwrap_or(0));
            let who = pane(&resolve::display_name(s), &s.id);
            f.tell.push(Fact::new(key, format!("{who} restarted: task {uid} is interrupted. Read it, then mark it seen.")));
        }
        let plan_ids: HashSet<&str> = plan_rows.iter().filter_map(|r| r.parent.as_deref()).collect();
        // Each plan with the idle panes it carries: the keys and the names.
        let mut plans: Vec<(String, Vec<String>, Vec<String>)> = Vec::new();
        let mut live: HashSet<&str> = HashSet::new();
        for g in &groups {
            let Some(s) = g.s else {
                // A gone pane cannot be marked seen: the fact names its open tasks.
                if !g.open.is_empty() {
                    let (what, verb) = tasks(&g.open);
                    f.tell.push(Fact::new(format!("gone:{}", g.key), format!("{} is gone: {what} {verb} open. Reassign each task or mark it done.", pane("", &g.key))));
                }
                continue;
            };
            live.insert(s.id.as_str());
            let name = resolve::display_name(s).to_string();
            let who = pane(&name, &s.id);
            let gen = s.generation().unwrap_or(0);
            let now = Now::of(Some(s));
            let pending = || {
                let uid = g.pending.first()?;
                Some(Fact::new(
                    pending_key(s, uid),
                    format!("{who} is idle: task {uid} is pending: skiff ledger send {uid} --enter"),
                ))
            };
            if let Some(scope) = &g.skipper {
                // A Skipper ends many turns while it coordinates: idle is not told.
                let bare = skiff_client::skipper::is_bare(s);
                let told = match now {
                    Now::Exit => Some(("exited", "exited", false)),
                    _ if g.restarted && bare => Some(("restarted", "restarted", false)),
                    Now::Waiting => Some(("waits", "is waiting", true)),
                    _ => None,
                };
                match told {
                    Some((word, phrase, waits)) => {
                        f.tell.push(Fact::new(format!("skipper-{word}:{}:{gen}", s.id), skipper_line(&name, phrase, waits, scope, &g.handoffs)));
                    }
                    None if now == Now::Idle => f.tell.extend(pending()),
                    None => {}
                }
                continue;
            }
            match now {
                Now::Gone => {}
                Now::Exit => f.tell.push(Fact::new(format!("exited:{}:{gen}", s.id), format!("{who} exited. Read it, then mark it seen."))),
                Now::Working => {
                    self.waited.remove(&s.id);
                    f.retired.insert(turn_key(s));
                }
                Now::Waiting => {
                    self.waited.insert(s.id.clone());
                    f.keep.insert(turn_key(s));
                    f.waits.push((s.id.clone(), name));
                }
                Now::Idle => {
                    if let Some(p) = pending() {
                        f.tell.push(p);
                        f.keep.insert(turn_key(s));
                        continue;
                    }
                    // Idle from a prompt, answered or turned down: a fact of
                    // its own, so it is told though the turn's fact was.
                    let key = if self.waited.contains(&s.id) { after_prompt_key(s) } else { turn_key(s) };
                    if let Some(plan) = plan_of(g, tasks_, &plan_ids) {
                        match plans.iter_mut().find(|p| p.0 == plan) {
                            Some(p) => {
                                p.1.push(key);
                                p.2.push(who);
                            }
                            None => plans.push((plan, vec![key], vec![who])),
                        }
                        continue;
                    }
                    // The program said its turn ended in an error: say so, not idle.
                    let failed = s.turn.end.as_deref() == Some("error") || s.program_status.as_ref().is_some_and(|p| p.state == "error");
                    let phrase = if failed { "failed" } else { "is idle" };
                    f.tell.push(Fact::new(key, format!("{who} {phrase}. Read it, then run skiff seen {}.", crate::print::short_id(&s.id))));
                }
            }
        }
        self.waited.retain(|id| live.contains(id.as_str()));
        for (plan, keys, panes) in plans {
            let (pending, rows): (Vec<&ledger::Row>, Vec<&ledger::Row>) = plan_rows.iter().filter(|r| r.parent.as_deref() == Some(plan.as_str())).partition(|r| r.state == "pending");
            let (waits, rows): (Vec<&ledger::Row>, Vec<&ledger::Row>) = rows.into_iter().partition(|r| waiting(r, all));
            let uids = |rs: Vec<&ledger::Row>| rs.iter().map(|r| r.uid.clone()).collect::<Vec<_>>();
            let p: Plan = (rows.iter().filter(|r| ended(r, all)).count(), rows.len(), uids(pending), uids(waits));
            // Held until every task of the plan that is neither pending nor waiting ended.
            if p.0 < p.1 {
                continue;
            }
            let key = format!("plan:{plan}:{}of{}:p{}:w{}:{}", p.0, p.1, p.2.join("+"), p.3.join("+"), keys.join("+"));
            f.tell.push(Fact::new(key, plan_line(&plan, &p, &panes)));
        }
        // The tasks skiff closed for a gone pane, by pane.
        let mut by_pane: Vec<(String, Vec<String>)> = Vec::new();
        for r in gone {
            let p = r.pane_id.clone().unwrap_or_default();
            match by_pane.iter_mut().find(|x| x.0 == p) {
                Some(x) => x.1.push(r.uid.clone()),
                None => by_pane.push((p, vec![r.uid.clone()])),
            }
        }
        for (p, uids) in by_pane {
            let (what, verb) = tasks(&uids);
            f.tell.push(Fact::new(
                format!("closed:{p}:{}", uids.join("+")),
                format!("{} is gone: {what} {verb} done with it. Tell the person, then run skiff ledger report {}.", pane("", &p), uids.join(" ")),
            ));
        }
        for r in handed {
            // The project Skipper's session name ("gesher Skipper"), as the sidebar shows it.
            let name = all
                .iter()
                .find(|s| s.skipper.as_deref() == Some(r.project.as_str()) && s.state != SessionState::Done)
                .map(|s| resolve::display_name(s).into_owned())
                .unwrap_or_else(|| format!("{} Skipper", skiff_client::skipper::scope_fleet(&r.project).unwrap_or(&r.project)));
            f.tell.push(Fact {
                key: format!("reported:{}", r.uid),
                text: format!("The {name} reported hand-off {uid}. Read its result. Tell the person, then run skiff ledger report {uid}.", uid = r.uid),
                report: Some(r.uid.clone()),
            });
        }
        for h in ready {
            let r = &h.row;
            let path = r.result_path.as_deref().unwrap_or("PATH");
            // Not all succeeded: the result says which did not.
            let say = if h.outcomes.iter().all(|(o, _)| *o == ledger::SUCCEEDED) { "" } else { ", and say which did not succeed and why" };
            f.tell.push(Fact::new(
                format!("ready:{}", r.uid),
                format!(
                    "hand-off {uid}: every task is done ({ended}). Write your result to {path}{say}, then run skiff ledger update {uid} --state done --result {path}",
                    uid = r.uid,
                    ended = h.ended(),
                ),
            ));
        }
        f
    }

    /// Notes whether the held lines wait, and why. Returns the log line for
    /// a new reason. A hold of [`HELD_AFTER`] or more sets the failure
    /// `held`, which the app shows on the Skipper's row; the end of the hold
    /// clears it. Another failure stays.
    pub(super) fn holds(&mut self, why: Option<String>, now: u64) -> Option<String> {
        let held = |f: &Option<WatchFailure>| f.as_ref().is_some_and(|f| f.kind == "held");
        let Some(why) = why else {
            self.hold = None;
            if held(&self.failure) {
                self.failure = None;
            }
            return None;
        };
        let since = self.hold.as_ref().map_or(now, |h| h.1);
        let new = self.hold.as_ref().is_none_or(|h| h.0 != why);
        self.hold = Some((why.clone(), since));
        let msg = format!("held: the agent cannot take a line: {why}");
        if now.saturating_sub(since) >= HELD_AFTER.as_millis() as u64 && (self.failure.is_none() || held(&self.failure)) {
            // The time is the start of the hold, so the registration stays the same while it lasts.
            self.failure = Some(WatchFailure { kind: "held".into(), message: why, at: since });
        }
        new.then_some(msg)
    }

    /// The failure after a delivery: a message that started no turn, or
    /// whose paste did not show, sets one; a message taken clears it; a
    /// refused one changes nothing.
    pub(super) fn after_delivery(&mut self, d: Delivery, msg: &str) {
        match d {
            Delivery::NoTurn | Delivery::Unseen => self.failure = Some(WatchFailure { kind: "undelivered".into(), message: msg.into(), at: now_ms() }),
            Delivery::Taken if self.failure.as_ref().is_some_and(|f| f.kind == "undelivered") => self.failure = None,
            Delivery::Taken | Delivery::Refused => {}
        }
    }

    /// The failure after a ledger read: [`LEDGER_FAILS`] bad reads in a row
    /// set one, a good read clears it.
    pub(super) fn after_ledger(&mut self, read: Result<(), &str>) {
        match read {
            Ok(()) => {
                self.bad_reads = 0;
                if self.failure.as_ref().is_some_and(|f| f.kind == "ledger") {
                    self.failure = None;
                }
            }
            Err(e) => {
                self.bad_reads += 1;
                if self.bad_reads >= LEDGER_FAILS && self.failure.as_ref().is_none_or(|f| f.kind == "ledger") {
                    self.failure = Some(WatchFailure { kind: "ledger".into(), message: e.into(), at: now_ms() });
                }
            }
        }
    }

    /// Tells skiffd this connection watches `skipper`, with the failure,
    /// overdue notices and panes it follows, when that changed since the last report on this
    /// connection.
    pub(super) async fn register(&mut self, c: &Client, skipper: &str) -> Result<()> {
        let now = (self.failure.clone(), self.follows.clone(), self.overdue.clone());
        if self.unregistered || self.sent.as_ref() == Some(&now) {
            return Ok(());
        }
        let req = Request::Watching { session: skipper.to_string(), failure: now.0.clone(), follows: now.1.clone(), overdue: now.2.clone() };
        match c.request(req).await? {
            Response::Ok => self.sent = Some(now),
            Response::Error { message } if message.starts_with("bad request") => {
                log("skiffd is too old to show this watcher in the app");
                self.unregistered = true;
            }
            Response::Error { message } => log(format!("cannot register with skiffd: {message}")),
            other => log(format!("cannot register with skiffd: unexpected reply {other:?}")),
        }
        Ok(())
    }
}
