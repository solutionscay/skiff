//! One `skiff ledger` command, matched and sequenced over the read and write sides.
use super::read::{
    container, full_list, join, keep, live, one, pane, pane_exact, print_attempts, print_one, print_rows, print_stale, project_of, rank, stale,
    state, sweep, top, tree, under, View,
};
use super::{brief, delivery, evidence, flush};
use super::schema::{open, open_at, NOW};
use super::write::{
    absolute, add_state, age, check_free, check_scope, check_send, check_writer, close, holders, folder_size, insert_in,
    kind_word, live_session, message, refused, settle_last_send, pane_lock, unsendable, prune, read_stdin, reopen, replace, report, restate, rows_word, scope, send_row, state_after, who, work_word,
    Caller, New, Scope, SendOpts,
};
use crate::{print, resolve, LedgerCmd};
use anyhow::Context;
use anyhow::{bail, Result};
use rusqlite::{params, TransactionBehavior};
use skiff_client::ledger::{gen, mark_live, path, roll_up, rows, stored, GONE, GRAND, INTERRUPTED};
use std::path::{Path, PathBuf};

/// Closes the tasks `held` once the send that replaces them is confirmed
/// (exit 0). A refused send leaves them as they were. So does a send not
/// confirmed (11: the paste did not show, 8: no turn started): the new task
/// is blocked, and the pane may still hold the old work. Passes the send's
/// code on.
pub(super) fn replaced(db: &mut rusqlite::Connection, held: &[skiff_client::ledger::Row], code: i32) -> Result<i32> {
    if code == 0 {
        replace(db, held, "replaced")?;
    } else if state_after(code).is_some() {
        for r in held {
            eprintln!("skiff: task {} stays {}: the send that replaces it was not confirmed. When the person has handled the pane, send the new task again with --replace", r.uid, r.state);
        }
    }
    Ok(code)
}

/// `--replace` on a pane whose agent works on a task it replaces: stop the
/// turn first, with `skiff interrupt`'s one key. `Some(code)`: nothing is
/// sent, and `add --send` adds its row as pending. A turn that did not stop leaves the tasks as they are. A turn that
/// stopped with text back in the input box closes them as interrupted, and
/// the pane needs the person: a paste would join that text. A pane with no
/// open turn, or none of the caller's tasks, takes no key.
///
/// Before the key, under the pane lock, it runs every check the send makes:
/// the task `row` (`None` for `add`, whose row is new and pending) must be
/// sendable, and the pane must take a send once its turn ended. A send that
/// would be refused stops nothing: `Some(code)`, and the tasks stay as they are.
async fn stop_for_replace(db: &mut rusqlite::Connection, socket: &Path, pane_id: Option<&str>, held: &[skiff_client::ledger::Row], row: Option<&skiff_client::ledger::Row>, shell: bool, exact: Option<(String, i64)>) -> Result<Option<i32>> {
    let Some(p) = pane_id.filter(|_| !held.is_empty()) else { return Ok(None) };
    let c = crate::connect(socket).await?;
    let all = c.list_sessions().await?;
    // With the exact session the caller saw, the stop acts on it, read on
    // this connection, or refuses.
    let s = match &exact {
        Some((id, g)) => live_session(&all, id, Some(*g))?,
        None => match resolve::session(&all, p) {
            Ok(s) => s,
            Err(_) => return Ok(None),
        },
    };
    if !s.turn.open {
        return Ok(None);
    }
    if let Some(row) = row {
        if let Some(other) = row.socket_other_than(socket) {
            bail!("task {} went to a pane on {other}, not on {}. Nothing was sent, and the pane was not stopped", row.uid, socket.display());
        }
        let last_undelivered = delivery::of(db, &row.uid)?.last().is_some_and(|a| a.evidence.as_deref().is_some_and(delivery::undelivered));
        if let Some(why) = unsendable(row, Some(s), last_undelivered) {
            bail!("{why}. The pane was not stopped");
        }
    }
    if let Some((code, msg)) = crate::sessions::refusal_after_stop(s, shell) {
        eprintln!("skiff: {msg} The pane was not stopped, and task {} stays {}", held[0].uid, held[0].state);
        return Ok(Some(code));
    }
    let code = crate::sessions::stop_turn(&c, s).await?;
    if code != 0 {
        eprintln!("skiff: the turn did not stop. Nothing was sent, and task {} stays {}", held[0].uid, held[0].state);
        return Ok(Some(code));
    }
    if let Some(text) = crate::sessions::box_text(&c, s).await? {
        replace(db, held, "interrupted")?;
        let who = format!("{} ({})", resolve::display_name(s), print::short_id(&s.id));
        eprintln!("skiff: {who}: the turn stopped, but its input box holds text ({} characters). A paste would join it. Nothing was sent. Check its pane.", text.chars().count());
        if let Err(e) = c.needs_you(&s.id, crate::sessions::CAUSE_BOX).await {
            eprintln!("skiff: cannot set {who} to need you: {e:#}");
        }
        return Ok(Some(crate::sessions::NOT_STOPPED));
    }
    Ok(None)
}

/// `--confirmed`: the tasks that hold the pane now, read under its lock,
/// must be the ones the person chose to replace. Empty: no check.
pub(super) fn check_confirmed(held: &[skiff_client::ledger::Row], confirmed: &[String]) -> Result<()> {
    confirmed_match(held.iter().map(|r| r.uid.as_str()).collect(), confirmed)
}

fn confirmed_match(mut now: Vec<&str>, confirmed: &[String]) -> Result<()> {
    if confirmed.is_empty() {
        return Ok(());
    }
    let mut asked: Vec<&str> = confirmed.iter().map(|u| u.trim()).filter(|u| !u.is_empty()).collect();
    now.sort_unstable();
    now.dedup();
    asked.sort_unstable();
    asked.dedup();
    if now != asked {
        let list = if now.is_empty() { "no task".to_owned() } else { now.join(", ") };
        return Err(refused("held", format!("the pane holds {list} now, not the tasks confirmed ({}). Nothing was stopped or sent", asked.join(", "))));
    }
    Ok(())
}

/// What `ledger send --expect-pane` holds the row to.
pub(super) struct Expected {
    pub pane: String,
    pub gen: Option<i64>,
    pub task: Option<String>,
}

/// The row still goes to the expected pane, at its generation, with the
/// expected text. Read under the expected pane's lock.
pub(super) fn expected_match(row: &skiff_client::ledger::Row, e: &Expected) -> Result<()> {
    let pane_ok = row.pane_id.as_deref() == Some(e.pane.as_str());
    let gen_ok = e.gen.is_none() || row.pane_gen == e.gen;
    let task_ok = e.task.as_deref().is_none_or(|t| t.trim() == row.task.trim());
    if pane_ok && gen_ok && task_ok {
        return Ok(());
    }
    let first = row.task.lines().next().unwrap_or_default();
    let first: String = first.chars().take(60).collect();
    Err(refused("changed", format!(
        "task {} changed since it was shown: it goes to {} (generation {}) with \"{first}\". Nothing was stopped or sent",
        row.uid,
        row.pane_id.as_deref().unwrap_or("no pane"),
        row.pane_gen.map_or_else(|| "?".to_owned(), |g| g.to_string())
    )))
}

/// The file in a hand-off's folder that says its new Skipper has not had
/// its first message yet. It holds that Skipper's session id.
const FIRST_OWED: &str = ".first-message";

fn first_owed_file(row: &skiff_client::ledger::Row) -> Option<std::path::PathBuf> {
    row.work_dir.as_deref().map(|d| Path::new(d).join(FIRST_OWED))
}

fn first_message_owed(row: &skiff_client::ledger::Row, session: &str) {
    if let Some(f) = first_owed_file(row) {
        if let Err(e) = std::fs::write(&f, session) {
            eprintln!("skiff: cannot write {}: {e}. If this hand-off is sent again, tell its Skipper to read its Skipper file", f.display());
        }
    }
}

fn first_message_sent(row: &skiff_client::ledger::Row) {
    if let Some(f) = first_owed_file(row) {
        match std::fs::remove_file(&f) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                eprintln!("skiff: cannot remove {}: {e}. Its Skipper will get its first message again", f.display());
            }
            _ => {}
        }
    }
}

/// The first message a hand-off's new Skipper still needs: the row's pane
/// is the session that started for it, and its instructions never went in.
fn first_message_due(row: &skiff_client::ledger::Row) -> Result<Option<String>> {
    let Some(f) = first_owed_file(row) else { return Ok(None) };
    let session = match std::fs::read_to_string(&f) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        // Not known whether its Skipper had its instructions: refuse, do not guess.
        Err(e) => bail!("cannot read {}: {e}. Nothing was sent", f.display()),
    };
    if row.pane_id.as_deref() != Some(session.trim()) {
        return Ok(None);
    }
    let scope = match skiff_client::skipper::scope_fleet(&row.project) {
        Some(fleet) => skiff_client::skipper::Scope::Fleet(fleet.to_owned()),
        None => skiff_client::skipper::Scope::Project(row.project.clone()),
    };
    Ok(Some(skiff_client::skipper::first_message(&skiff_core::config::load()?, &scope)?))
}

/// True when `ledger update` was given no field to change.
pub(super) fn no_change(fields: &[&Option<String>]) -> bool {
    fields.iter().all(|f| f.is_none())
}

/// A row this call added, as it was written: its pane and the pane's
/// generation then. A retry checks against these, never a later read.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Inserted {
    pub uid: String,
    pub pane: Option<String>,
    pub generation: Option<i64>,
}

fn insert_and_print(db: &mut rusqlite::Connection, file: &Path, new: New, guarded: bool, inserted: &mut Option<Inserted>) -> Result<skiff_client::ledger::Row> {
    let (pane, generation) = (new.pane_id.clone(), new.pane_gen);
    // Exact sends keep the inserted snapshot. Plain sends read the row after printing.
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (id, uid, result, plan) = insert_in(&tx, file, new)?;
    let row = one(&tx, &uid)?;
    tx.commit()?;
    *inserted = Some(Inserted { uid: uid.clone(), pane: pane.clone(), generation });
    let dir = row.work_dir.as_deref().unwrap_or_default();
    super::say(&format!("id {id}\nuid {uid}\nfolder {dir}\nresult {result}"));
    if let Some(p) = pane.filter(|_| guarded) {
        super::say(&format!("pane {p}"));
        if let Some(g) = generation {
            super::say(&format!("generation {g}"));
        }
    }
    if let Some(p) = plan {
        // A task under a hand-off names the hand-off.
        super::say(&format!("{} {p}", one(db, &p).map(|r| r.kind).unwrap_or_else(|_| "plan".into())));
    }
    if guarded { Ok(row) } else { one(db, &uid) }
}

/// The task text: `-` reads it from stdin, as `skiff send -` does.
fn task_text(task: String) -> Result<String> {
    if task != "-" {
        return Ok(task);
    }
    Ok(read_stdin()?.trim_end().to_string())
}

/// `inserted`: the row this call added, set as soon as it exists, so a
/// later error still names it.
pub(super) async fn run_one(socket: &Path, cmd: LedgerCmd, person: bool, inserted: &mut Option<Inserted>) -> Result<i32> {
    match cmd {
        LedgerCmd::Add { pane: p, task, title, plan: is_plan, parent, project, state: st, result, reference, task_type, expect, send, enter, shell, replace, confirmed, expect_gen, json: _ } => {
            let task_type = task_type.as_deref().map(skiff_core::tasks::check_name).transpose()?.map(str::to_string);
            let expects = expect.as_deref().map(evidence::expects).transpose()?.map(str::to_string);
            let task = task_text(task)?;
            if is_plan && expects.is_some() {
                bail!("a plan leaves no evidence of its own: give --expect to its tasks");
            }
            let st = add_state(st.as_deref(), is_plan, send)?.to_string();
            // With --expect-gen: the exact session the caller picked, by id
            // and generation, checked again on each connection that stops or sends.
            let exact = match (&p, expect_gen) {
                (Some(p), Some(g)) => Some((p.clone(), g)),
                _ => None,
            };
            let target = match (p, &exact) {
                (Some(_), Some((id, g))) => Some(pane_exact(socket, id, *g).await?),
                (Some(p), None) if !is_plan => Some(pane(socket, &p).await?),
                _ => None,
            };
            let (pane_id, pane_gen, project) = match &target {
                Some(s) => (Some(s.id.clone()), gen(s), project.unwrap_or_else(|| project_of(s))),
                None => (None, None, project.unwrap_or_default()),
            };
            let file = path()?;
            let here = pane_id.as_ref().map(|_| socket.display().to_string());
            let mut db = open_at(&file)?;
            let caller = check_writer(socket, &db, person).await?;
            if let Some(s) = &target {
                check_scope(&caller, s)?;
            }
            let owner = match parent.as_deref() {
                Some(p) => caller.check_parent(&container(&db, p)?)?,
                None => caller.owner().to_string(),
            };
            // One pane, one task: refuse before the row exists. The lock
            // holds the pane from this check to the end of the send.
            let _lock = match (&pane_id, send) {
                (Some(p), true) => Some(pane_lock(&file, p)?),
                _ => None,
            };
            let held = match (&pane_id, send) {
                (Some(p), true) => holders(&db, p, socket, &owner, None)?,
                _ => Vec::new(),
            };
            check_free(&held, replace)?;
            check_confirmed(&held, &confirmed)?;
            let stopped = stop_for_replace(&mut db, socket, pane_id.as_deref(), &held, None, shell, exact.clone()).await?;
            let new = New { plan: is_plan, parent, pane_id, pane_gen, project, task, title, state: st, result, reference, task_type, socket: here, owner, handoff: false, expects };
            let row = insert_and_print(&mut db, &file, new, exact.is_some(), inserted)?;
            let uid = &row.uid;
            // The stop failed: the task waits as `ledger send --replace` leaves it.
            if let Some(code) = stopped {
                eprintln!("skiff: task {uid} stays pending. Send it with: skiff ledger send {uid} --enter --replace");
                return Ok(code);
            }
            if send {
                let code = send_row(socket, &db, &row, SendOpts { text: Vec::new(), enter, shell, expect: exact }).await?;
                return replaced(&mut db, &held, code);
            }
        }
        LedgerCmd::Handoff { project, task, title, parent, expect, no_brief, exact_session, json: _ } => {
            let task = task_text(task)?;
            let expects = expect.as_deref().map(evidence::expects).transpose()?.map(str::to_string);
            let file = path()?;
            let mut db = open_at(&file)?;
            let caller = check_writer(socket, &db, person).await?;
            if matches!(caller, Caller::Project(_)) {
                bail!("a project or fleet Skipper does not hand off. Add your own tasks with skiff ledger add. Nothing changed");
            }
            let cfg = skiff_core::config::load()?;
            let target = scope(&cfg, &project)?;
            if let Some(p) = parent.as_deref() {
                let c = container(&db, p)?;
                if c.is_handoff() {
                    // A follow-up: it joins the hand-off's plan, or a new plan wraps both.
                    caller.check(&c)?;
                    if let Some(plan) = c.parent.as_deref() {
                        caller.check_parent(&one(&db, plan)?)?;
                    }
                } else {
                    caller.check_parent(&c)?;
                }
            }
            let c = crate::connect(socket).await?;
            let (ps, key, name, scope) = match target {
                Scope::Project(p) => {
                    // One Skipper per project: its fleet's Skipper takes the work.
                    if let Some(f) = skiff_client::skipper::commanding_fleet(&cfg, &c.list_sessions().await?, &p) {
                        bail!("{p} is in {f}, which has a fleet Skipper. Use: skiff ledger handoff {f}. Nothing changed");
                    }
                    (crate::skipper::start_project(socket, &c, &p).await?, p.clone(), p.clone(), skiff_client::skipper::Scope::Project(p))
                }
                Scope::Fleet(f) => {
                    let fs = crate::skipper::start_fleet(socket, &c, &f, crate::skipper::Over::Refuse).await?;
                    (fs.skipper, skiff_client::skipper::fleet_scope(&f), f.clone(), skiff_client::skipper::Scope::Fleet(f))
                }
            };
            let s = &ps.session;
            let exact = if exact_session { Some((s.id.clone(), super::send_generation(s)?)) } else { None };
            let new = New {
                plan: false,
                parent,
                pane_id: Some(s.id.clone()),
                pane_gen: gen(s),
                project: key,
                task,
                title,
                state: "pending".into(),
                result: None,
                reference: None,
                task_type: None,
                socket: Some(socket.display().to_string()),
                owner: GRAND.into(),
                handoff: true,
                expects,
            };
            let row = insert_and_print(&mut db, &file, new, exact.is_some(), inserted)?;
            let uid = &row.uid;
            if !no_brief {
                if let Err(e) = write_brief(socket, &db, &row, &s.id, ps.created).await {
                    eprintln!("skiff: no brief for {uid}: {e:#}");
                }
            }
            let mut text = message(&row);
            if ps.created {
                // A new agent takes its instructions first, then the task, in
                // one turn. Until they go in, the hand-off's folder says so:
                // `ledger send` of this row then sends them again.
                first_message_owed(&row, &s.id);
                text = format!("{} Then take this hand-off. {text}", skiff_client::skipper::first_message(&skiff_core::config::load()?, &scope)?);
                crate::skipper::ready(&c, &s.id).await?;
                super::say(&format!("started the {name} Skipper"));
            }
            let code = send_row(socket, &db, &row, SendOpts { text: vec![text], enter: true, shell: false, expect: exact }).await?;
            // Only a confirmed send (0) delivered the instructions. On 8 or
            // 11 the text may sit in the box or was never submitted.
            if ps.created && code == 0 {
                first_message_sent(&row);
            }
            return Ok(code);
        }
        LedgerCmd::Brief { id, json } => {
            let db = open()?;
            let r = one(&db, &id)?;
            if !r.is_handoff() {
                eprintln!("skiff: {} {} is not a hand-off. Only a hand-off has a brief", r.kind, r.uid);
                return Ok(1);
            }
            let all = full_list(socket).await;
            let b = current_brief(socket, &db, &r, all.as_deref())?;
            if json {
                let (bytes, items, left_out) = b.as_ref().map(|b| (b.text.len(), b.items, b.left_out)).unwrap_or_default();
                print::json(&serde_json::json!({ "uid": r.uid, "scope": r.project, "bytes": bytes, "items": items, "left_out": left_out }))?;
            } else {
                match b {
                    Some(b) => print!("{}", b.text),
                    None => eprintln!("skiff: hand-off {} has no cited work and no open work", r.uid),
                }
            }
        }
        LedgerCmd::Send { id, text, enter, shell, replace, confirmed, expect_pane, expect_gen, expect_task, json: _ } => {
            let file = path()?;
            let mut db = open()?;
            let caller = check_writer(socket, &db, person).await?;
            let row = one(&db, &id)?;
            caller.check(&row)?;
            let expected = match expect_pane {
                Some(pane) => {
                    let Some(gen) = expect_gen else { bail!("--expect-pane needs --expect-gen: the session's start. Nothing was sent") };
                    Some(Expected { pane, gen: Some(gen), task: expect_task.map(task_text).transpose()? })
                }
                None => None,
            };
            // A hand-off goes to a Skipper, which holds many. A task's pane
            // is held from the check to the end of the send; the row is read
            // again under the lock. With --expect-pane, the lock is the
            // expected pane's, and the row must still go there as it was.
            let lock_pane = expected.as_ref().map(|e| e.pane.as_str())
                .or_else(|| row.pane_id.as_deref().filter(|_| row.kind == "task"));
            let lock = lock_pane.map(|p| pane_lock(&file, p)).transpose()?;
            let row = if let Some(e) = &expected {
                check_send(&db, &row)?;
                expected_match(&row, e)?;
                if settle_last_send(&db, &row)? {
                    return Ok(0);
                }
                row
            } else if lock.is_some() {
                one(&db, &id)?
            } else {
                row
            };
            let held = match row.pane_id.as_deref().filter(|_| row.kind == "task") {
                Some(p) => holders(&db, p, socket, &row.owner, Some(row.id))?,
                None => Vec::new(),
            };
            check_free(&held, replace)?;
            check_confirmed(&held, &confirmed)?;
            // The session the caller saw, by id and generation: each action
            // reads it on its own connection and acts on that session only.
            let exact = expected.as_ref().map(|e| (e.pane.clone(), e.gen.unwrap_or_default()));
            if let Some(code) = stop_for_replace(&mut db, socket, row.pane_id.as_deref(), &held, Some(&row), shell, exact.clone()).await? {
                return Ok(code);
            }
            // A new Skipper whose first message did not go in gets it now, before the hand-off.
            let first = if row.is_handoff() && text.is_empty() { first_message_due(&row)? } else { None };
            let text = match &first {
                Some(f) => vec![format!("{f} Then take this hand-off. {}", message(&row))],
                None => text,
            };
            let code = send_row(socket, &db, &row, SendOpts { text, enter, shell, expect: exact }).await?;
            if first.is_some() && code == 0 {
                first_message_sent(&row);
            }
            return replaced(&mut db, &held, code);
        }
        LedgerCmd::Update { id, state: st, result, task, title, pane: p, project, parent, reference, task_type, outcome, expect, commit } => {
            // A bare update would only set updated_at: stale work would look new.
            if no_change(&[&st, &result, &task, &title, &p, &project, &parent, &reference, &task_type, &outcome, &expect, &commit]) {
                bail!("give at least one change to {id}: --state, --outcome, --result, --task, --title, --pane, --project, --parent, --ref, --type, --expect or --commit. Nothing changed");
            }
            let mut st = st.as_deref().map(state).transpose()?;
            let task_type = task_type.as_deref().map(skiff_core::tasks::check_name).transpose()?;
            let outcome = outcome.as_deref().map(evidence::outcome).transpose()?;
            let expects = expect.as_deref().map(evidence::expects).transpose()?;
            // An outcome ends the task.
            match (outcome, st) {
                (Some(o), Some(s)) if s != "done" => bail!("the outcome {o} is for a done task, not a {s} one. Nothing changed"),
                (Some(_), None) => st = Some("done"),
                _ => {}
            }
            let file = path()?;
            let mut db = open_at(&file)?;
            let caller = check_writer(socket, &db, person).await?;
            let row = one(&db, &id)?;
            // A project Skipper reports the hand-off it was given: its state and result.
            let report_only = task.is_none() && title.is_none() && p.is_none() && project.is_none() && parent.is_none() && reference.is_none() && task_type.is_none() && expects.is_none();
            if report_only {
                caller.check_report(&row)?;
            } else {
                caller.check(&row)?;
            }
            if let Some(p) = parent.as_deref() {
                if caller.check_parent(&container(&db, p)?)? != row.owner {
                    bail!("{} is {}'s {}, and {p} is not. Move it under a plan of {}", row.uid, who(&row.owner), kind_word(&row.kind), who(&row.owner));
                }
            }
            if row.is_plan() && (p.is_some() || parent.is_some()) {
                bail!("ledger row {id} is a plan: it has no pane and no plan above it");
            }
            if row.is_plan() && (outcome.is_some() || expects.is_some() || commit.is_some()) {
                bail!("ledger row {id} is a plan: its tasks have the outcomes and the evidence");
            }
            // A new pane, or a new send to the same one, starts from the
            // pane's program as it is now.
            let (pane_id, gen) = match (&p, st) {
                (Some(p), _) => {
                    let s = pane(socket, p).await?;
                    check_scope(&caller, &s)?;
                    (Some(s.id.clone()), Some(gen(&s)))
                }
                (None, Some("sent")) if !row.is_plan() && row.socket_other_than(socket).is_none() => {
                    let all = live(socket).await.unwrap_or_default();
                    let s = row.pane_id.as_deref().and_then(|p| resolve::session(&all, p).ok());
                    (None, s.map(gen))
                }
                _ => (None, None),
            };
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if parent.as_deref().is_some_and(|p| one(&tx, p).is_ok_and(|p| p.id == row.id)) {
                bail!("task {} cannot join its own work. Nothing changed", row.uid);
            }
            let parent = parent.as_deref().map(|p| join(&tx, &file, p)).transpose()?.map(|p| p.uid);
            // A new pane is on this socket.
            let here = pane_id.as_ref().map(|_| socket.display().to_string());
            tx.execute(
                &format!(
                    "UPDATE tasks SET state = coalesce(?2, state), result_path = coalesce(?3, result_path), task = coalesce(?4, task),
                     pane_id = coalesce(?5, pane_id), project = coalesce(?6, project), parent = coalesce(?7, parent), ref = coalesce(?8, ref),
                     pane_gen = CASE WHEN ?9 THEN ?10 ELSE pane_gen END, type = coalesce(?11, type), socket = coalesce(?12, socket), title = coalesce(?13, title),
                     closed_at = CASE WHEN ?7 IS NULL THEN closed_at END, gone_at = CASE WHEN ?2 IS NULL AND ?5 IS NULL THEN gone_at END,
                     updated_at = {NOW} WHERE id = ?1"
                ),
                params![row.id, st, result.as_deref().map(|r| stored(file.parent(), &absolute(r))), task, pane_id, project, parent, reference, gen.is_some(), gen.flatten(), task_type, here, title],
            )?;
            tx.execute(
                "UPDATE tasks SET expects = coalesce(?2, expects), commit_ref = coalesce(?3, commit_ref) WHERE id = ?1",
                params![row.id, expects, commit],
            )?;
            let now = one(&tx, &row.uid)?;
            restate(&tx, &now, st)?;
            // Set done now: check the evidence, then record how it ended.
            let found = (st == Some("done") && !now.is_plan()).then(|| evidence::check(&now, socket)).flatten();
            if st == Some("done") && !now.is_plan() {
                let o = evidence::settle(outcome, found.as_ref());
                tx.execute("UPDATE tasks SET outcome = ?2 WHERE id = ?1", params![row.id, o])?;
            }
            tx.commit()?;
            match &found {
                Some(evidence::Evidence::Seen(t)) => println!("{} {}: {t}", kind_word(&now.kind), now.uid),
                Some(evidence::Evidence::Missing(t)) => {
                    let o = evidence::settle(outcome, found.as_ref());
                    eprintln!("skiff: {} {} is done, outcome {o}: {t}", kind_word(&now.kind), now.uid);
                }
                Some(evidence::Evidence::Unchecked(t)) => eprintln!("skiff: {} {}: {t}", kind_word(&now.kind), now.uid),
                None => {}
            }
        }
        LedgerCmd::Ls { state: st, all, closed, unreported, json } => {
            if let Some(s) = st.as_deref().filter(|s| *s != INTERRUPTED && *s != GONE) {
                state(s)?;
            }
            let view = if all {
                View::All
            } else if closed {
                View::Closed
            } else if unreported {
                View::Unreported
            } else {
                View::Open
            };
            let mut db = open()?;
            let all = full_list(socket).await;
            sweep(&mut db, socket, all.as_deref())?;
            let mut list = rows(&db, "", None)?;
            mark_live(socket, all.as_deref(), &mut list);
            roll_up(&mut list);
            keep(&mut list, view);
            if let Some(s) = &st {
                list.retain(|r| r.shown_state() == s);
            }
            let mut list = tree(list);
            // Stable: each work keeps its tasks under it.
            list.sort_by_key(|(r, _)| rank(r.bucket));
            if json {
                print::json(&list.iter().map(|(r, _)| r).collect::<Vec<_>>())?;
            } else {
                print_rows(&list, matches!(view, View::Closed | View::All));
            }
        }
        LedgerCmd::Stale { older_than, json } => {
            let secs = age(&older_than)?;
            let db = open()?;
            let sessions = full_list(socket).await;
            let cutoff: String = db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?1)", [format!("-{secs} seconds")], |r| r.get(0))?;
            let held: std::collections::HashSet<String> = {
                let mut st = db.prepare("SELECT uid FROM tasks WHERE reopened_at IS NOT NULL")?;
                let out = st.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<_>>()?;
                out
            };
            let mut list = rows(&db, "", None)?;
            mark_live(socket, sessions.as_deref(), &mut list);
            let found = stale(&list, &held, sessions.as_deref(), &cutoff);
            if json {
                let out: Vec<_> = found
                    .iter()
                    .map(|s| serde_json::json!({ "work": s.work, "uid": s.row.uid, "kind": s.row.kind, "state": s.row.shown_state(), "outcome": s.row.outcome, "owner": s.row.owner, "project": s.row.project, "pane": s.row.pane_id, "session": s.session, "changed": s.changed, "why": s.why }))
                    .collect();
                print::json(&out)?;
            } else if found.is_empty() {
                println!("no stale work: all open work changed in the last {older_than}, or an agent works on it");
            } else {
                print_stale(&found);
                let works: std::collections::HashSet<&str> = found.iter().map(|s| s.work.as_str()).collect();
                println!("{} {} in {} {}. Nothing changed", found.len(), rows_word(found.len()), works.len(), work_word(works.len()));
            }
        }
        LedgerCmd::Report { ids, all } => {
            let mut db = open()?;
            let caller = check_writer(socket, &db, person).await?;
            let n = report(&mut db, &caller, &ids, all)?;
            println!("reported {n} {}", rows_word(n));
        }
        LedgerCmd::Close { ids, flush, json } => {
            let mut db = open()?;
            let caller = check_writer(socket, &db, person).await?;
            let n = close(&mut db, &caller, &ids)?;
            if flush {
                let heads = ids.iter().map(|id| one(&db, id).map(|r| r.uid)).collect::<Result<std::collections::HashSet<_>>>()?;
                let work = skiff_client::ledger::prune_closed(&mut db, |r| heads.contains(&r.uid), 0, false)?;
                flush::remove(&mut db, socket, work, json).await?;
            } else if json {
                print::json(&serde_json::json!({ "closed": n }))?;
            } else {
                println!("closed {n} {}", work_word(n));
            }
        }
        LedgerCmd::Reopen { ids } => {
            let mut db = open()?;
            let caller = check_writer(socket, &db, person).await?;
            let n = reopen(&mut db, &caller, &ids)?;
            println!("reopened {n} {}", work_word(n));
        }
        LedgerCmd::Prune { older_than, yes, flush, json } => {
            let secs = age(&older_than)?;
            let mut db = open()?;
            let caller = check_writer(socket, &db, person).await?;
            // The journal goes by age alone, whatever work is closed.
            if yes {
                skiff_client::ledger::prune_journal(&db)?;
            }
            // The rows first, so the rule still sees them while it judges their folders.
            let mut gone = prune(&mut db, &caller, secs, false)?;
            if gone.is_empty() && !json {
                println!("no work was closed more than {older_than} ago. Nothing changed");
                return Ok(0);
            }
            if yes && flush {
                flush::remove(&mut db, socket, gone, json).await?;
                return Ok(0);
            }
            let dirs: Vec<PathBuf> = gone.iter().filter_map(|r| r.work_dir.as_deref().map(PathBuf::from)).collect();
            let gone_now = if yes { prune(&mut db, &caller, secs, true)? } else { Vec::new() };
            if json {
                print::json(&serde_json::json!({ "removed": gone_now.len(), "rows": if yes { &gone_now } else { &gone } }))?;
                return Ok(0);
            }
            let n = gone.len();
            mark_live(socket, full_list(socket).await.as_deref(), &mut gone);
            print_rows(&tree(gone), true);
            if yes {
                let n = gone_now.len();
                println!("removed {n} {}. The work folders and result files stay", rows_word(n));
            } else {
                let (files, bytes) = dirs.iter().map(|d| folder_size(d)).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
                println!(
                    "would remove {n} {}. Nothing changed. Their work folders hold {files} files ({}). Run again with --yes to remove the rows, and add --flush to flush eligible folders and end task panes",
                    rows_word(n),
                    skiff_client::agent_folder::size(bytes)
                );
            }
        }
        LedgerCmd::Show { id, json } => {
            let mut db = open()?;
            let all = full_list(socket).await;
            sweep(&mut db, socket, all.as_deref())?;
            let r = one(&db, &id)?;
            // The whole work: a plan's state and the bucket come from its tasks.
            let h = top(&db, &r)?;
            let mut work = under(&db, &h)?;
            work.push(h.clone());
            mark_live(socket, all.as_deref(), &mut work);
            roll_up(&mut work);
            let closed = h.closed_at.clone();
            let r = work.into_iter().find(|w| w.uid == r.uid).context("the row left the ledger")?;
            let attempts = delivery::of(&db, &r.uid)?;
            if json {
                let mut v = serde_json::to_value(&r)?;
                v["deliveries"] = serde_json::to_value(&attempts)?;
                print::json(&v)?;
            } else {
                print_one(&r, closed.as_deref());
                print_attempts(&attempts);
            }
        }
        LedgerCmd::Dir { id } => {
            let r = one(&open()?, &id)?;
            match (&r.work_dir, &r.result_path) {
                (Some(d), _) => println!("{d}"),
                (None, Some(p)) => {
                    eprintln!("skiff: row {} is from before work folders and has none. Its result: {p}", r.uid);
                    return Ok(1);
                }
                (None, None) => {
                    eprintln!("skiff: row {} is from before work folders and has none", r.uid);
                    return Ok(1);
                }
            }
        }
        LedgerCmd::Rm { id, flush, json } => {
            let mut db = open()?;
            let caller = check_writer(socket, &db, person).await?;
            let row = one(&db, &id)?;
            caller.check(&row)?;
            if row.is_plan() || row.is_handoff() {
                let n: i64 = db.query_row("SELECT count(*) FROM tasks WHERE parent = ?1", [&row.uid], |r| r.get(0))?;
                if n > 0 {
                    bail!("{} {id} still has {n} tasks. Remove them first", row.kind);
                }
            }
            if flush {
                flush::remove(&mut db, socket, vec![row], json).await?;
                return Ok(0);
            }
            db.execute("DELETE FROM tasks WHERE id = ?1", [row.id])?;
            if json {
                print::json(&serde_json::json!({ "removed": 1, "rows": [row] }))?;
            } else if let Some(d) = row.work_dir.as_ref().filter(|d| Path::new(d).exists()) {
                println!("removed {} {}. Its work folder stays: {d}", kind_word(&row.kind), row.uid);
            } else {
                println!("removed {} {}", kind_word(&row.kind), row.uid);
            }
        }
    }
    Ok(0)
}

/// The brief of hand-off `h` as of now, from every row with its shown state.
fn current_brief(socket: &Path, db: &rusqlite::Connection, h: &skiff_client::ledger::Row, all: Option<&[skiff_core::session::SessionInfo]>) -> Result<Option<brief::Brief>> {
    let mut list = rows(db, "", None)?;
    mark_live(socket, all, &mut list);
    roll_up(&mut list);
    let now: String = db.query_row(&format!("SELECT {NOW}"), [], |r| r.get(0))?;
    let h = list.iter().find(|r| r.uid == h.uid).cloned().unwrap_or_else(|| h.clone());
    Ok(brief::build(&list, &h, &brief::names(all), &now))
}

/// Writes `brief.md` for the new hand-off `h` to the Skipper session `pane`,
/// unless that session already got the same brief. A new Skipper always gets it.
async fn write_brief(socket: &Path, db: &rusqlite::Connection, h: &skiff_client::ledger::Row, pane: &str, new_skipper: bool) -> Result<()> {
    let all = full_list(socket).await;
    let Some(b) = current_brief(socket, db, h, all.as_deref())? else { return Ok(()) };
    let last = brief::last_sent(db, h, pane)?;
    brief::write(h, &b, last.as_deref(), new_skipper)?;
    Ok(())
}

#[cfg(test)]
mod confirmed_tests {
    use super::confirmed_match;

    /// Replace stops only the tasks the person saw: a task that finished and
    /// another that started in its place, or one more task, refuse.
    #[test]
    fn replace_refuses_a_set_other_than_the_confirmed_one() {
        let c = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(confirmed_match(vec!["b", "a"], &c(&["a", "b"])).is_ok());
        assert!(confirmed_match(vec!["c"], &c(&["a"])).is_err());
        assert!(confirmed_match(vec!["a", "b"], &c(&["a"])).is_err());
        assert!(confirmed_match(vec![], &c(&["a"])).is_err());
        // No confirmed list: the CLI's own --replace, as before.
        assert!(confirmed_match(vec!["a"], &[]).is_ok());
    }
}

#[cfg(test)]
mod expected_tests {
    use super::{expected_match, Expected};

    fn row(pane: &str, gen: i64, task: &str) -> skiff_client::ledger::Row {
        let mut r = crate::watch::tests::row(1, "aa000001", pane, "pending", Some(gen));
        r.task = task.into();
        r
    }

    fn live(id: &str, started_at: u64) -> skiff_core::session::SessionInfo {
        let mut s: skiff_core::session::SessionInfo = serde_json::from_value(serde_json::json!({
            "id": id, "label": id, "role": "agent", "cwd": "/", "command": "claude", "args": [],
            "state": "idle", "cols": 80, "rows": 24, "pid": null, "exit_code": null, "unread": false,
        }))
        .expect("a session");
        s.started_at = started_at;
        s
    }

    /// Send again goes only to the live session the caller saw: the same
    /// id started at the same time. A restore reuses the id with a new
    /// start; a ledger row that still names the old start does not count.
    #[test]
    fn send_again_needs_the_live_session_it_saw() {
        use super::live_session;
        assert_eq!(live_session(&[live("p10", 3), live("p1", 3)], "p1", Some(3)).unwrap().id, "p1");
        assert!(live_session(&[live("p1", 4)], "p1", Some(3)).is_err());
        assert!(live_session(&[live("p10", 3)], "p1", Some(3)).is_err());
        // A session named after the picked id is another session.
        let mut named = live("q2", 3);
        named.name = Some("p1".into());
        assert!(live_session(&[named], "p1", Some(3)).is_err());
        assert!(live_session(&[], "p1", Some(3)).is_err());
        assert!(live_session(&[live("p1", 3)], "p1", None).is_err());
    }

    /// Send again goes only to the pane, generation and text the dialog
    /// showed: a row moved to another pane, a restarted pane or new text refuse.
    #[test]
    fn send_again_refuses_a_changed_row() {
        let e = Expected { pane: "p1".into(), gen: Some(3), task: Some("Fix the total.".into()) };
        assert!(expected_match(&row("p1", 3, "Fix the total.\n"), &e).is_ok());
        assert!(expected_match(&row("p2", 3, "Fix the total."), &e).is_err());
        assert!(expected_match(&row("p1", 4, "Fix the total."), &e).is_err());
        assert!(expected_match(&row("p1", 3, "Delete the repo."), &e).is_err());
    }
}
