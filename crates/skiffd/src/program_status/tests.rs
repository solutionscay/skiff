use super::*;

fn set(body: &str) -> (Option<String>, Record) {
    match parse(body.as_bytes()) {
        Some(Report::Set { id, record }) => (id, record),
        other => panic!("{body}: {other:?}"),
    }
}

fn b64(s: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(s)
}

#[test]
fn idle_turn_duration_boundary() {
    use crate::session::MIN_TURN_MS;

    for (elapsed, printed, input, expected) in [
        (MIN_TURN_MS - 1, true, true, false),
        (MIN_TURN_MS, true, true, true),
        (MIN_TURN_MS + 1, true, true, true),
        (MIN_TURN_MS, false, true, false),
        (MIN_TURN_MS, true, false, false),
    ] {
        let mut turns = Turns::default();
        assert!(!turns.step(None, Some(State::Idle), 100, 0, 0).ended());
        assert_eq!(turns.step(Some(State::Idle), Some(State::Working), 200, input as u64, 0), TurnStep::Opened);
        assert_eq!(
            turns.step(Some(State::Working), Some(State::Idle), 200 + elapsed, input as u64, printed as u64).ended(),
            expected,
            "elapsed={elapsed}, printed={printed}, input={input}",
        );
    }
}

#[test]
fn reads_the_agents_reports() {
    let (id, r) = set("state=working:app=codex");
    assert_eq!(
        (id, r.state, r.app.as_deref()),
        (None, State::Working, Some("codex"))
    );
    let msg = "YXBwcm92ZSBCYXNoOiBta2RpciAvdG1wL29zYzc1MDEtZGVueS10ZXN0";
    let (_, r) = set(&format!(
        "state=blocked:app=claude-code:kind=permission:msg={msg}"
    ));
    assert_eq!(r.state, State::Blocked);
    assert_eq!(r.kind, Some(Kind::Permission));
    assert_eq!(
        r.msg.as_deref(),
        Some("approve Bash: mkdir /tmp/osc7501-deny-test")
    );
    assert_eq!(parse(b"state=clear"), Some(Report::Clear { id: None }));
    assert_eq!(parse(b"?"), Some(Report::Probe));
}

#[test]
fn ignores_what_the_spec_ignores() {
    // No state, an unknown state, a bad id, a report over its size.
    assert_eq!(parse(b"app=codex"), None);
    assert_eq!(parse(b"state=sleeping"), None);
    assert_eq!(parse(b"state=working:id=a//b"), None);
    assert_eq!(parse(b"state=working:id=a b"), None);
    assert_eq!(
        parse(&[b"state=working:x=".as_slice(), &[b'a'; MAX_BODY]].concat()),
        None
    );
    assert_eq!(parse(b""), None);
    assert_eq!(parse(b"\xff\xfe"), None);
    // A bad pair is skipped and the rest still counts; the last of a repeated key wins.
    let (_, r) = set("bogus:=x:state=idle:Kind=x:app=a;b:state=working:future=1");
    assert_eq!((r.state, r.app), (State::Working, None));
    // kind only with blocked, progress only with working or blocked, both in range.
    let (_, r) = set("state=done:kind=permission:progress=50");
    assert_eq!((r.kind, r.progress), (None, None));
    assert_eq!(set("state=working:progress=101").1.progress, None);
    assert_eq!(set("state=working:progress=+5").1.progress, None);
    assert_eq!(set("state=working:progress=42").1.progress, Some(42));
    assert_eq!(set("state=blocked:kind=telepathy").1.kind, None);
    assert_eq!(
        set(&format!("state=idle:app={}", "a".repeat(33))).1.app,
        None
    );
    // app is [A-Za-z0-9_.+-]{1,32}; outside it, app is absent.
    assert_eq!(set("state=idle:app=a,b").1.app, None);
    assert_eq!(set("state=idle:app=a/b").1.app, None);
    assert_eq!(set("state=idle:app=claude-code_1.2+x").1.app.as_deref(), Some("claude-code_1.2+x"));
    // A key over 16 bytes breaks a limit: the whole report goes.
    assert_eq!(parse(b"state=working:abcdefghijklmnopq=1"), None);
    assert!(parse(b"state=working:abcdefghijklmnop=1").is_some());
}

#[test]
fn trims_whitespace_around_keys_and_values() {
    let (id, r) = set(" state = blocked :\tkind=question : id= a/b :app= codex ");
    assert_eq!(
        (id.as_deref(), r.state, r.kind, r.app.as_deref()),
        (Some("a/b"), State::Blocked, Some(Kind::Question), Some("codex"))
    );
}

#[test]
fn cleans_and_caps_the_message() {
    let (_, r) = set(&format!(
        "state=blocked:msg={}",
        b64("rm -rf\n\x1b[31mbuild\u{202e}txt.exe\x07")
    ));
    assert_eq!(r.msg.as_deref(), Some("rm -rf [31mbuildtxt.exe"));
    // Not base64: the field goes, the report stays.
    let (_, r) = set("state=blocked:kind=question:msg=@@@");
    assert_eq!(
        (r.state, r.kind, r.msg),
        (State::Blocked, Some(Kind::Question), None)
    );
    // Unpadded base64 reads too.
    assert_eq!(set("state=idle:title=aGk").1.title.as_deref(), Some("hi"));
    let long = "é".repeat(1500);
    let msg = set(&format!("state=blocked:msg={}", b64(&long)))
        .1
        .msg
        .unwrap();
    assert!(
        msg.len() <= MAX_MSG && msg.chars().all(|c| c == 'é'),
        "{}",
        msg.len()
    );
    assert_eq!(set(&format!("state=idle:msg={}", b64(" \n "))).1.msg, None);
}

#[test]
fn records_by_id_and_clear() {
    let mut r = Records::default();
    for body in [
        "state=working",
        "state=working:id=build",
        "state=done:id=build/test",
        "state=error:id=lint",
        "state=idle:id=buildx",
    ] {
        r.apply(parse(body.as_bytes()).unwrap());
    }
    assert_eq!(r.len(), 5);
    // A report replaces its record whole.
    r.apply(parse(b"state=blocked:id=lint").unwrap());
    assert_eq!(r.get("lint").unwrap().state, State::Blocked);
    // Clear takes the record and those under it, not a sibling that shares a prefix.
    r.apply(parse(b"state=clear:id=build").unwrap());
    assert!(r.get("build").is_none() && r.get("build/test").is_none());
    assert!(r.get("buildx").is_some() && r.root().is_some());
    r.apply(parse(b"state=clear:id=").unwrap_or(Report::Probe));
    assert_eq!(r.len(), 3, "an empty id is a bad id: the report is ignored");
    r.apply(parse(b"state=clear").unwrap());
    assert!(r.is_empty());
}

#[test]
fn a_live_report_decides_the_state() {
    use SessionState::*;
    for now in [Working, Waiting, Idle] {
        assert_eq!(session_state(Some(State::Working), now), Working);
        assert_eq!(session_state(Some(State::Blocked), now), Waiting);
        for s in [State::Idle, State::Done, State::Error] {
            assert_eq!(session_state(Some(s), now), Idle);
        }
    }
    // With no root record, the other rules decide from where it stands.
    assert_eq!(session_state(None, Waiting), Working);
    assert_eq!(session_state(None, Idle), Idle);
    assert_eq!(session_state(None, Working), Working);
    // done and error end a turn once; idle ends none.
    let step = |old, new| Turns::default().step(old, new, 0, 0, 0);
    assert_eq!(step(Some(State::Working), Some(State::Done)), TurnStep::Closed(Some(End::Done)));
    assert_eq!(step(None, Some(State::Error)), TurnStep::Closed(Some(End::Error)));
    assert_eq!(step(Some(State::Done), Some(State::Error)), TurnStep::Closed(Some(End::Error)));
    assert_eq!(step(Some(State::Done), Some(State::Done)), TurnStep::None);
    assert_eq!(step(Some(State::Blocked), Some(State::Idle)), TurnStep::None);
    assert_eq!(step(Some(State::Done), None), TurnStep::None);
}

#[test]
fn drops_the_least_recently_updated_record() {
    let mut r = Records::default();
    r.apply(parse(b"state=working").unwrap());
    for i in 0..MAX_RECORDS {
        r.apply(parse(format!("state=working:id=t{i}").as_bytes()).unwrap());
    }
    assert_eq!(r.len(), MAX_RECORDS);
    assert!(r.root().is_none() && r.get("t0").is_some());
}

#[test]
fn the_view_lists_children_and_only_a_result_outlives_its_program() {
    let mut r = Records::default();
    for body in [
        "state=working:app=grok",
        "state=blocked:id=s2:kind=question",
        "state=working:id=s1",
    ] {
        r.apply(parse(body.as_bytes()).unwrap());
    }
    let view = r.view().unwrap();
    let ids: Vec<_> = view
        .children
        .iter()
        .map(|c| (c.id.as_str(), c.state.as_str()))
        .collect();
    assert_eq!(ids, [("s1", "working"), ("s2", "blocked")]);
    assert_eq!(view.children[1].kind.as_deref(), Some("question"));
    assert_eq!(
        r.clone().end(),
        None,
        "a working program left nothing to read"
    );
    r.apply(parse(b"state=error:msg=Ym9vbQ==").unwrap());
    let kept = r.end().unwrap();
    assert_eq!(
        (kept.state.as_str(), kept.ended, kept.msg.as_deref()),
        ("error", true, Some("boom"))
    );
    assert!(kept.children.is_empty() && r.is_empty());
    // A child's done or error outlives the program too; its working does not.
    for body in ["state=done", "state=done:id=s1", "state=error:id=s2", "state=working:id=s3"] {
        r.apply(parse(body.as_bytes()).unwrap());
    }
    let kept = r.end().unwrap();
    let ids: Vec<_> = kept.children.iter().map(|c| (c.id.as_str(), c.state.as_str())).collect();
    assert_eq!(ids, [("s1", "done"), ("s2", "error")]);
    assert!(r.is_empty());
    let mut a = view.clone();
    a.msg = Some("Thinking".into());
    assert!(Records::minor_change(&view, &a));
    a.state = "idle".into();
    assert!(!Records::minor_change(&view, &a));
}

/// Working back to idle ends a turn, when the user started it and it
/// worked long enough to print: the end of a program that never says done,
/// and a turn the user interrupted in one that does. Not its startup, not a
/// prompt turned down, and not work it reports after a done.
#[test]
fn idle_ends_a_turn_the_user_started() {
    use State::*;
    let (i, w, b, d) = (Some(Idle), Some(Working), Some(Blocked), Some(Done));
    // (old, new, ms, input, output) in order; the turn ends it tells.
    type Step = (Option<State>, Option<State>, u64, u64, u64);
    let run = |steps: &[Step]| {
        let mut t = Turns::default();
        steps
            .iter()
            .map(|&(o, n, at, inp, out)| t.step(o, n, at, inp, out).ended())
            .collect::<Vec<_>>()
    };
    // Started by the user, 2 s of output: a turn.
    assert_eq!(
        run(&[(None, i, 0, 5, 0), (i, w, 100, 6, 10), (w, i, 2100, 6, 900)]),
        [false, false, true]
    );
    // Its own startup work, with no input since it first reported.
    assert_eq!(
        run(&[(None, i, 0, 5, 0), (i, w, 100, 5, 10), (w, i, 2600, 5, 900)]),
        [false, false, false]
    );
    // Too short, or nothing printed.
    assert!(!run(&[(None, i, 0, 5, 0), (i, w, 100, 6, 10), (w, i, 900, 6, 900)])[2]);
    assert!(!run(&[(None, i, 0, 5, 0), (i, w, 100, 6, 10), (w, i, 2100, 6, 10)])[2]);
    // A first turn denied: straight to idle, or through a short working.
    assert!(
        !run(&[
            (None, i, 0, 5, 0),
            (i, w, 100, 6, 10),
            (w, b, 2100, 6, 500),
            (b, i, 4000, 7, 600)
        ])[3]
    );
    assert!(
        !run(&[
            (None, i, 0, 5, 0),
            (i, w, 100, 6, 10),
            (w, b, 2100, 6, 500),
            (b, w, 4000, 7, 600),
            (w, i, 4010, 7, 620)
        ])[4]
    );
    // A program that says done: the next turn, interrupted with Esc, ends
    // with idle (Claude Code, Codex, Grok, Antigravity).
    assert_eq!(
        run(&[
            (None, i, 0, 5, 0),
            (i, w, 100, 6, 10),
            (w, d, 2100, 6, 900),
            (d, w, 3000, 7, 900),
            (w, i, 6000, 8, 2000)
        ]),
        [false, false, true, false, true]
    );
    // Work it reports after its done with no new input (Claude Code's
    // background shell) ends no second turn.
    assert_eq!(
        run(&[(None, i, 0, 5, 0), (i, w, 100, 6, 10), (w, d, 2100, 6, 900), (d, w, 2200, 6, 900), (w, i, 9000, 6, 2000)]),
        [false, false, true, false, false]
    );
}

/// The one rule that opens and closes a turn (#309, #311). A turn opens
/// with `working`, stays open through `blocked`, and closes with `done`,
/// `error` or `idle`. Work after a `done` with no input is background work:
/// it opens no turn, so a send can go in. Input during it opens the turn at
/// the next report, and that turn's end counts.
#[test]
fn a_turn_opens_and_closes_by_one_rule() {
    use State::*;
    use TurnStep::{Closed, Opened};
    let (i, w, b, d) = (Some(Idle), Some(Working), Some(Blocked), Some(Done));
    let mut t = Turns::default();
    let mut go = |o, n, at, inp, out| t.step(o, n, at, inp, out);
    assert_eq!(go(None, i, 0, 5, 0), TurnStep::None);
    // A turn with a prompt in it, answered.
    assert_eq!(go(i, w, 100, 6, 10), Opened);
    assert_eq!(go(w, b, 500, 6, 50), TurnStep::None);
    assert_eq!(go(b, w, 900, 7, 60), TurnStep::None);
    assert_eq!(go(w, d, 5000, 7, 900), Closed(Some(End::Done)));
    // Claude Code's "1 shell still running": working again, no input.
    assert_eq!(go(d, w, 5100, 7, 900), TurnStep::None);
    assert_eq!(go(w, w, 6000, 7, 950), TurnStep::None);
    // The person, or a send, types into it: the next report opens a turn.
    assert_eq!(go(w, w, 7000, 8, 1000), Opened);
    assert_eq!(go(w, w, 7500, 8, 1100), TurnStep::None);
    // Esc: idle, not done. It counts: input came, and it printed for 1.5 s.
    assert_eq!(go(w, i, 9000, 8, 2000), Closed(Some(End::Stopped)));
    // Background work that ends by itself closes nothing.
    assert_eq!(go(i, w, 9100, 9, 2000), Opened);
    assert_eq!(go(w, d, 12000, 9, 3000), Closed(Some(End::Done)));
    assert_eq!(go(d, w, 12100, 9, 3000), TurnStep::None);
    assert_eq!(go(w, i, 20000, 9, 3500), TurnStep::None);
    // A prompt turned down closes the open turn with nothing to read.
    assert_eq!(go(i, w, 20100, 10, 3500), Opened);
    assert_eq!(go(w, b, 23000, 10, 3600), TurnStep::None);
    assert_eq!(go(b, i, 24000, 11, 3700), Closed(None));
    // The program's reports end mid-turn.
    assert_eq!(go(i, w, 24100, 12, 3700), Opened);
    assert_eq!(go(w, None, 24200, 12, 3700), Closed(None));
}

/// One PTY read can hold several reports (#317). Each takes its own step:
/// `working, done, working` with no new input is one turn that counts, and
/// the work after `done` is background work, so no turn is open.
#[test]
fn a_turn_inside_one_read_counts_and_work_after_done_opens_none() {
    use State::*;
    let (w, d) = (Some(Working), Some(Done));
    let mut t = Turns::default();
    let steps = [t.step(None, w, 100, 5, 0), t.step(w, d, 100, 5, 0), t.step(d, w, 100, 5, 0)];
    assert_eq!(steps, [TurnStep::Opened, TurnStep::Closed(Some(End::Done)), TurnStep::None]);
    assert_eq!(steps.iter().filter(|s| s.ended()).count(), 1);
    assert!(!t.open);
}

/// With new input between `done` and `working`, the work is a new turn.
#[test]
fn input_after_done_opens_one_turn() {
    use State::*;
    let (w, d) = (Some(Working), Some(Done));
    let mut t = Turns::default();
    let steps = [t.step(None, w, 100, 5, 0), t.step(w, d, 100, 5, 0), t.step(d, w, 100, 6, 0)];
    assert_eq!(steps, [TurnStep::Opened, TurnStep::Closed(Some(End::Done)), TurnStep::Opened]);
    assert!(t.open);
}
