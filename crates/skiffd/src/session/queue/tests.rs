use super::*;

/// An agent that reports, with `seq` turns ended, the last one as `end`.
fn agent(seq: u64, end: &str, open: bool) -> SessionInfo {
    serde_json::from_value(serde_json::json!({
        "id": "s", "label": "a", "role": "agent", "cwd": "/", "command": "claude", "args": [],
        "state": if open { "working" } else { "idle" }, "cols": 80, "rows": 24, "pid": null, "exit_code": null,
        "foreground_program": "claude", "turn": { "seq": seq, "open": open, "end": end },
    }))
    .unwrap()
}

fn line(after: u64, texts: &[&str]) -> Line {
    let messages = texts.iter().zip(1..).map(|(t, id)| Queued { id, text: t.to_string(), added_at: 0, by: None, agent: Some("claude".into()), app: None, state: QUEUED.into() }).collect();
    Line { after, why: None, messages }
}

#[test]
fn done_advances_and_error_stop_prompt_and_draft_hold() {
    // Added while turn 3 was open (2 ended before it).
    let l = line(2, &["a", "b"]);
    assert_eq!(l.hold(&agent(2, "done", true), 0), Err(None), "the turn is open");
    assert_eq!(l.hold(&agent(3, "done", false), 0), Ok(()));
    assert_eq!(l.hold(&agent(3, "error", false), 0), Err(Some("the last turn ended: error".into())));
    assert_eq!(l.hold(&agent(3, "stopped", false), 0), Err(Some("the last turn ended: stopped".into())));
    // It goes on after the next done.
    assert_eq!(l.hold(&agent(4, "done", false), 0), Ok(()));

    let mut prompt = agent(3, "done", false);
    prompt.state = SessionState::Waiting;
    assert_eq!(l.hold(&prompt, 0), Err(Some("the session waits for a person".into())));
    let mut draft = agent(3, "done", false);
    draft.draft = true;
    assert_eq!(l.hold(&draft, 0), Err(Some("the person has a draft".into())));
    let mut typed = agent(3, "done", false);
    typed.last_person_input_at = Some(10_000);
    assert!(l.hold(&typed, 12_000).is_err());
    assert_eq!(l.hold(&typed, 15_000), Ok(()));
    let mut shell = agent(3, "done", false);
    shell.foreground_program = Some("bash".into());
    assert_eq!(l.hold(&shell, 0), Err(Some("another program is in front".into())));
}

#[test]
fn a_delivery_sends_each_message_once_and_in_order() {
    let mut l = line(2, &["a", "b"]);
    // Delivery of "a" starts at seq 3. Exit 0: it leaves, and "b" waits for turn 4.
    l.after = 3;
    l.settle(1, 0, "", 2, 3);
    assert_eq!(l.messages.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), ["b"]);
    assert_eq!(l.hold(&agent(3, "done", false), 0), Err(Some("waiting for the next completed turn".into())), "no second message into the same turn");
    assert_eq!(l.hold(&agent(4, "done", false), 0), Ok(()));
    // Refused, nothing typed: it stays first and goes at the next look.
    l.after = 4;
    l.settle(2, 9, "took input", 3, 4);
    assert_eq!(l.hold(&agent(4, "done", false), 0), Ok(()));
    // Not confirmed: it stays, and no turn's end sends it again.
    l.settle(2, 8, "no turn started", 3, 4);
    assert_eq!(l.messages[0].state, NOT_CONFIRMED);
    assert!(l.hold(&agent(9, "done", false), 0).is_err());
    // Any other exit: the line shows the reason until the next done.
    let mut l = line(2, &["a"]);
    l.settle(1, 5, "a shell is in front", 2, 3);
    assert_eq!(l.hold(&agent(3, "done", false), 0), Err(Some("a shell is in front".into())));
    assert_eq!(l.hold(&agent(4, "done", false), 0), Ok(()));
}

#[test]
fn a_reload_loses_no_message_and_sends_none_twice() {
    let mut q = Lines { next: 3, lines: BTreeMap::from([("s".to_string(), line(2, &["a", "b", "c"]))]) };
    q.lines.get_mut("s").unwrap().messages[0].state = SENDING.into();
    let text = serde_json::to_string(&q).unwrap();

    // A reload during the delivery of "a": all three stay, and "a" is not sent again.
    let back = Lines::load(&text, false).unwrap();
    let l = &back.lines["s"];
    assert_eq!(l.messages.len(), 3);
    assert_eq!(l.messages[0].state, NOT_CONFIRMED);
    assert_eq!(l.hold(&agent(3, "done", false), 0), Err(Some("the first message is not confirmed".into())));
    assert_eq!(back.next, 3, "ids go on");

    // A reload between two messages: the line goes on at the next done.
    q.lines.get_mut("s").unwrap().messages.remove(0);
    let back = Lines::load(&serde_json::to_string(&q).unwrap(), false).unwrap();
    assert_eq!(back.lines["s"].hold(&agent(3, "done", false), 0), Ok(()));

    // A restart of skiffd: the program is gone, and the line waits.
    let back = Lines::load(&text, true).unwrap();
    assert_eq!(back.lines["s"].messages.len(), 3);
    let mut shell = agent(0, "done", false);
    shell.foreground_program = Some("bash".into());
    assert!(back.lines["s"].hold(&shell, 0).is_err());
}

#[test]
fn an_interrupt_holds_the_line_until_its_own_message_is_done() {
    // `send --interrupt` stops turn 3. Its message goes as turn 4, and the line goes on after it.
    let l = line(2, &["a"]);
    assert!(l.hold(&agent(3, "stopped", false), 0).is_err());
    assert_eq!(l.hold(&agent(3, "stopped", true), 0), Err(None));
    assert_eq!(l.hold(&agent(4, "done", false), 0), Ok(()));
}

#[test]
fn a_failed_workspace_load_keeps_every_line() {
    let mut q = Lines { next: 1, lines: BTreeMap::from([("s".to_string(), line(0, &["a"]))]) };
    assert!(!q.prune(true, |_| false), "no session is listed, and none is closed");
    assert_eq!(q.lines["s"].messages.len(), 1);
    assert!(q.prune(false, |_| false), "a closed session takes its line");
    assert!(q.lines.is_empty());
}

#[test]
fn a_message_goes_only_to_the_program_that_reported_the_same_name() {
    let mut l = line(2, &["a"]);
    l.messages[0].agent = Some("python3".into());
    l.messages[0].app = Some("alpha".into());
    let reports = |app: &str, state: &str| {
        let mut s = agent(3, "done", false);
        s.foreground_program = Some("python3".into());
        s.program_status = serde_json::from_value(serde_json::json!({ "state": state, "app": app })).unwrap();
        s
    };
    assert_eq!(l.hold(&reports("alpha", "done"), 0), Ok(()));
    assert_eq!(l.hold(&reports("beta", "done"), 0), Err(Some("another program is in front".into())));
    assert_eq!(l.hold(&reports("alpha", "working"), 0), Err(None), "work after done, with no new turn");
}
