//! Reading an agent's screen: its rows, the input box rows, and the desktop notification.

use std::process::Stdio;

use alacritty_terminal::{
    grid::Dimensions,
    index::{Column, Line},
    term::cell::Flags,
};
use anyhow::Result;
use skiff_client::Client;
use skiff_core::screen::{box_rule, codex_input};

use crate::peek;

/// The visible rows of session `id` now.
pub async fn read_rows(c: &Client, id: &str) -> Result<Vec<String>> {
    let (data, cols, rows) = peek::snapshot(c, id).await?;
    Ok(rows_of(&data, cols, rows))
}

/// The text of each visible row of a snapshot, trimmed at the end.
pub fn rows_of(data: &[u8], cols: u16, rows: u16) -> Vec<String> {
    rows_and_cursor(data, cols, rows).0
}

/// Visible text and zero-based cursor (row, column) from the same snapshot.
pub fn rows_and_cursor(data: &[u8], cols: u16, rows: u16) -> (Vec<String>, (usize, usize)) {
    let term = peek::term(data, cols, rows);
    let grid = term.grid();
    let lines = (0..grid.screen_lines() as i32)
        .map(|l| {
            let row = &grid[Line(l)];
            let mut all = String::new();
            for c in 0..grid.columns() {
                let cell = &row[Column(c)];
                if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                    continue;
                }
                all.push(if cell.c == '\0' { ' ' } else { cell.c });
            }
            all.trim_end().to_string()
        })
        .collect();
    let point = grid.cursor.point;
    (lines, (point.line.0 as usize, point.column.0))
}

/// The visible row range inside the agent's input box: the last one on the
/// screen.
pub fn input_box_rows(rows: &[String], agent: &str) -> Option<std::ops::Range<usize>> {
    // An agent that draws inline leaves blank rows under a short screen.
    let end = rows.iter().rposition(|a| !a.is_empty()).map_or(0, |i| i + 1);
    let claude = agent == "claude";
    // Claude Code's box grows to almost half of a tall pane before it scrolls.
    let start = end.saturating_sub(if claude { 16.max(rows.len() / 2 + 4) } else { 16 });
    let near = &rows[start..end];
    if agent == "codex" {
        let line = start + near.iter().rposition(|all| codex_input(all))?;
        return Some(line..line + 1);
    }
    let cols = rows.iter().map(|a| a.chars().count()).max().unwrap_or(0);
    let border = |a: &str| a.trim().chars().count() >= 8 && if claude { claude_border(a, cols) } else { box_rule(a, cols) };
    let mut marks: Vec<usize> = near.iter().enumerate().filter(|(_, a)| border(a)).map(|(i, _)| i).collect();
    // A count of the rows above is only in a top border: no box ends there.
    while claude && marks.last().is_some_and(|&i| rows_above(&near[i]).is_some()) {
        marks.pop();
    }
    let [.., top, bottom] = marks[..] else { return None };
    if bottom - top < 2 {
        return None;
    }
    Some(start + top + 1..start + bottom)
}

/// Whether a row is a border of Claude Code's input box. It starts in the
/// first column: the rows in the box are indented, so a pasted rule is none.
/// The top border can hold a count of hidden rows and the session's name.
/// In a narrow pane these take more of the row than [`box_rule`] permits.
fn claude_border(row: &str, cols: usize) -> bool {
    let labeled = row.starts_with('─') && row.ends_with('─') && row.chars().count() * 2 >= cols;
    labeled || (!row.starts_with(char::is_whitespace) && box_rule(row, cols))
}

/// The count of hidden rows in the top border of Claude Code's input box
/// when it scrolled: `─── ↑ 2 more ───`, also with the session's name.
pub fn rows_above(row: &str) -> Option<usize> {
    let (count, rest) = row.strip_prefix('─')?.trim_start_matches('─').strip_prefix(" ↑ ")?.split_once(" more ")?;
    if !rest.ends_with('─') {
        return None;
    }
    count.parse().ok()
}

/// Best effort. A missing tool leaves the log line as the only sign.
pub fn desktop_notify(title: &str, body: &str) {
    let mut cmd = if cfg!(target_os = "macos") {
        let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let mut c = std::process::Command::new("osascript");
        c.arg("-e").arg(format!("display notification \"{}\" with title \"{}\"", esc(body), esc(title)));
        c
    } else {
        let mut c = std::process::Command::new("notify-send");
        c.args(["--urgency=critical", "--app-name=Skiff", "--", title, body]);
        c
    };
    if let Ok(mut ch) = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        // Reap it without blocking the watcher.
        std::thread::spawn(move || {
            let _ = ch.wait();
        });
    }
}
