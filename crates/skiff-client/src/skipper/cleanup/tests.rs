use super::*;
use rusqlite::Connection;

/// A session of the Skipper of `scope` in `state`.
fn session(scope: &str, state: &str) -> SessionInfo {
    serde_json::from_value(serde_json::json!({"id": format!("s-{scope}"), "label": "Skipper", "role": "agent", "cwd": "/a", "command": "claude",
        "args": [], "state": state, "cols": 80, "rows": 24, "pid": 7, "exit_code": null, "skipper": scope}))
    .unwrap()
}

/// Ledger rows: `(uid, owner, work_dir, closed)`, one task each.
fn ledger(rows: &[(&str, &str, Option<&Path>, bool)]) -> Vec<crate::ledger::Row> {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(
        "CREATE TABLE tasks (id INTEGER PRIMARY KEY, uid TEXT, kind TEXT, parent TEXT, pane_id TEXT, pane_gen INTEGER, project TEXT,
           task TEXT, sent_at TEXT, state TEXT, result_path TEXT, ref TEXT, updated_at TEXT, type TEXT, socket TEXT, reported_at TEXT, title TEXT,
           closed_at TEXT, gone_at TEXT, owner TEXT NOT NULL DEFAULT 'grand', reopened_at TEXT, work_dir TEXT, flushed_at TEXT);",
    )
    .unwrap();
    for (uid, owner, dir, closed) in rows {
        db.execute(
            "INSERT INTO tasks (uid, kind, project, task, sent_at, state, updated_at, owner, work_dir, closed_at) VALUES (?1, 'task', '', 't', 'x', 'done', '2026-11-01T10:00:00Z', ?2, ?3, ?4)",
            rusqlite::params![uid, owner, dir.map(|d| d.display().to_string()), closed.then_some("2026-11-02T10:00:00Z")],
        )
        .unwrap();
    }
    crate::ledger::rows(&db, "", None).unwrap()
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// #307: Remove takes only a Skipper's setup files. A folder with a result
/// keeps the result and stays; an empty one goes. A Skipper that runs, or
/// whose work or hand-off is open, keeps everything, and the others go on.
/// A name that would leave the agent folder, and a Skipper folder that is a
/// link, remove nothing.
#[test]
fn remove_keeps_results_and_refuses_running_open_and_bad_scopes() {
    let base = std::env::temp_dir().join(format!("skiff-cleanup-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let top = base.join("skiff-agent");
    let p = |n: &str| top.join("projects").join(n);
    // Has a result: the setup goes, the result and its folders stay.
    for f in ["SKIPPER.md", "SKIPPER.md.bak", "avatar.toml"] {
        write(&p("kept").join(f), "x");
    }
    write(&p("kept/results/a1b2c3d4-t/result.md"), "the result");
    // No result: the folder goes with its empty results/.
    write(&p("empty/SKIPPER.md"), "x");
    std::fs::create_dir_all(p("empty/results")).unwrap();
    // A fleet Skipper with a face only.
    write(&top.join("fleets/web/avatar.toml"), "x");
    // Runs, owns open work, or has an open hand-off in its folder.
    for n in ["live", "busy", "handed"] {
        write(&p(n).join("SKIPPER.md"), "x");
    }
    // A Skipper folder that is a link to a folder outside.
    write(&base.join("outside/SKIPPER.md"), "keep me");
    std::os::unix::fs::symlink(base.join("outside"), p("linked")).unwrap();
    write(&base.join("secret"), "keep me");

    // #307: Last used's fallback is the newest of the Skipper's own file and
    // each entry directly in its results/; a file deeper down does not count.
    let at = |path: &Path, secs: u64| std::fs::File::options().write(true).open(path).or_else(|_| std::fs::File::open(path)).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs)).unwrap();
    at(&p("kept/SKIPPER.md"), 1_000);
    at(&p("kept/results/a1b2c3d4-t/result.md"), 9_000);
    at(&p("kept/results/a1b2c3d4-t"), 2_000);
    assert_eq!(files_newest(&p("kept/SKIPPER.md"), &p("kept")), Some(2_000_000));
    at(&p("kept/SKIPPER.md"), 3_000);
    assert_eq!(files_newest(&p("kept/SKIPPER.md"), &p("kept")), Some(3_000_000));
    assert_eq!(files_newest(&p("linked/SKIPPER.md"), &p("linked")), None, "a Skipper folder that is a link gives no date");

    let sessions = [session("live", "working"), session("kept", "done")];
    let rows = ledger(&[
        ("t1", "busy", None, false),
        ("t2", "grand", Some(&p("handed/results/x")), false),
        ("t3", "kept", Some(&p("kept/results/a1b2c3d4-t")), true),
    ]);
    let mut dropped = Vec::new();
    let scopes: Vec<String> = ["kept", "empty", "fleet:web", "live", "busy", "handed", "linked", "../secret", "a/b", "..", "kept"].map(String::from).to_vec();
    let out = remove_in(&top, &scopes, Some(&sessions), Some(&rows), |s| {
        dropped.push(s.to_string());
        Ok(())
    });
    let errs: Vec<(&str, Option<&str>)> = out.iter().map(|r| (r.scope.as_str(), r.error.as_deref())).collect();
    assert_eq!(errs.len(), 10, "one entry per scope, a repeat once");
    for ok in ["kept", "empty", "fleet:web"] {
        assert!(errs.contains(&(ok, None)), "{ok}: {errs:?}");
    }
    assert!(errs.contains(&("live", Some(RUNNING))));
    assert!(errs.contains(&("busy", Some(OPEN_WORK))));
    assert!(errs.contains(&("handed", Some(OPEN_WORK))));
    for bad in ["linked", "../secret", "a/b", ".."] {
        assert!(errs.iter().any(|(s, e)| *s == bad && e.is_some()), "{bad}: {errs:?}");
    }
    assert_eq!(dropped, ["kept", "empty", "fleet:web"]);

    // The setup went; the result stayed.
    assert!(!p("kept/SKIPPER.md").exists() && !p("kept/SKIPPER.md.bak").exists() && !p("kept/avatar.toml").exists());
    assert_eq!(std::fs::read_to_string(p("kept/results/a1b2c3d4-t/result.md")).unwrap(), "the result");
    assert!(!p("empty").exists());
    assert!(!top.join("fleets/web").exists());
    // Refused: untouched.
    for n in ["live", "busy", "handed"] {
        assert!(p(n).join("SKIPPER.md").is_file(), "{n}");
    }
    assert_eq!(std::fs::read_to_string(base.join("outside/SKIPPER.md")).unwrap(), "keep me");
    assert_eq!(std::fs::read_to_string(base.join("secret")).unwrap(), "keep me");

    // Without the sessions or the ledger, nothing goes.
    write(&p("again/SKIPPER.md"), "x");
    let one = vec!["again".to_string()];
    assert_eq!(remove_in(&top, &one, None, Some(&rows), |_| Ok(()))[0].error.as_deref(), Some(NO_SESSIONS));
    assert_eq!(remove_in(&top, &one, Some(&sessions), None, |_| Ok(()))[0].error.as_deref(), Some(NO_LEDGER));
    assert!(p("again/SKIPPER.md").is_file());
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn ledger_times_read_as_unix_ms() {
    assert_eq!(unix_ms("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(unix_ms("2026-11-01T10:00:00Z"), Some(1_793_527_200_000));
    assert_eq!(unix_ms("x"), None);
}
