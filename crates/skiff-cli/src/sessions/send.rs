use std::{io::Read, time::Duration};

use anyhow::{bail, Context, Result};
use skiff_client::Client;
use skiff_core::watch::{basename, SHELLS};
use skiff_core::session::{Gate, Refusal, Role, SessionInfo, SessionState};

use crate::{peek, print, resolve, watch};

/// Why `send` must not type into `s`, as an exit code and a message.
/// `here` is `SKIFF_SESSION`; `caller_shell` is the caller's `SHELL`.
/// Checks run in a fixed order; `--shell` relaxes only the last one.
pub(super) fn refusal(s: &SessionInfo, here: Option<&str>, shell_ok: bool, caller_shell: Option<&str>) -> Option<(i32, String)> {
    let who = format!("{} ({})", resolve::display_name(s), print::short_id(&s.id));
    if here.is_some_and(|h| h == s.id) {
        return Some((7, format!("{who} is your own session. Send to another session.")));
    }
    // The daemon's own rule, read here to say why before anything is typed.
    // The submit applies it again, at the moment it types.
    if let Some(why) = s.refuses(Gate::Ready) {
        return Some(refused(s, &why));
    }
    if shell_ok {
        return None;
    }
    let prog = s.foreground_program.as_deref().map(basename).unwrap_or("");
    if prog.is_empty() {
        return Some((
            5,
            format!("Skiff cannot identify the foreground program of {who}. Use --shell to send anyway."),
        ));
    }
    let caller = caller_shell.map(basename).unwrap_or("");
    if SHELLS.contains(&prog) || (!caller.is_empty() && prog == caller) {
        // `skiff new -- CMD` and custom agents run under a `sh` launch
        // wrapper, so their own program does not show.
        if prog == "sh" && s.role != Role::Shell {
            return Some((
                5,
                format!("Skiff cannot identify the program in front of {who}; it shows the launch shell. Use --shell to send anyway."),
            ));
        }
        return Some((5, format!("{who} has a shell ({prog}) in front. Use --shell to type a command into it.")));
    }
    None
}

/// The refusal `send` would give `s` once its open turn ended: every check
/// of [`refusal`] but a working session. `--replace` reads it before it
/// stops the turn, so a send that would be refused stops nothing.
pub fn refusal_after_stop(s: &SessionInfo, shell_ok: bool) -> Option<(i32, String)> {
    let here = std::env::var("SKIFF_SESSION").ok().filter(|h| !h.is_empty());
    let caller_shell = std::env::var("SHELL").ok();
    let mut stopped = s.clone();
    stopped.turn.open = false;
    refusal(&stopped, here.as_deref(), shell_ok, caller_shell.as_deref())
}

/// `send`'s exit code and message for a submit skiffd refused, or would.
pub(super) fn refused(s: &SessionInfo, why: &Refusal) -> (i32, String) {
    let who = format!("{} ({})", resolve::display_name(s), print::short_id(&s.id));
    match why {
        Refusal::Waiting { cause } => (3, waiting_msg(&resolve::display_name(s), &s.id, cause.as_deref())),
        Refusal::Working => (4, format!("{who} is busy. Skiff does not type into a working session.")),
        Refusal::Done => (6, format!("{who} is done. Its program exited.")),
        Refusal::Input => (9, format!("{who} took input after the check. Nothing was typed.")),
    }
}

/// The message for a session that needs a person: `send` and `wait` share it.
/// A wait that a send set names `skiff unblock`.
pub fn waiting_msg(name: &str, id: &str, cause: Option<&str>) -> String {
    let short = print::short_id(id);
    if cause.is_some_and(|c| c.starts_with(skiff_core::protocol::SEND_NOT_CONFIRMED)) {
        let cause = cause.unwrap_or_default();
        return format!("{name} ({short}) is waiting: {cause}. Check its pane with skiff peek {short}. skiff unblock {short} ends this wait and types nothing.");
    }
    let why = match cause {
        Some("bell") => "it rang the bell",
        Some("prompt") => "a prompt on screen asks for an answer",
        Some("title") => "its title asks for an action",
        Some("report") => "it reported that it is blocked",
        Some(other) => other,
        // A daemon older than `waiting_cause`, or it no longer waits.
        None => "approval prompt or bell",
    };
    format!("{name} ({short}) is waiting: {why}. Check its pane in Skiff.")
}

pub struct Send<'a> {
    pub text: &'a [String],
    pub enter: bool,
    pub raw: bool,
    pub shell: bool,
    /// The text `-` reads stdin. False when the caller read it already.
    pub stdin: bool,
}

/// `send`'s exit code when the pasted text did not show on the agent's
/// screen. Enter was not pressed.
pub const PASTE_UNSEEN: i32 = 11;
/// `send`'s exit code when Enter went to a known agent, but no turn started.
pub const NO_TURN: i32 = 8;

/// The step of a send that the agent's screen or state did not confirm.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Unconfirmed {
    Paste(Miss),
    Enter,
}

/// What the screen showed when a paste was not confirmed in time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Miss {
    /// The screen changed, but it does not show the text. The name and the
    /// cause text ("the input box changed") are the ledger's, from when
    /// Skiff looked for a box.
    BoxChanged,
    /// Nothing changed.
    NoChange,
}

impl Unconfirmed {
    /// The pane's waiting cause. Each starts with `send not confirmed: `
    /// and the step.
    pub fn cause(self) -> &'static str {
        // Each starts with skiff_core::protocol::SEND_NOT_CONFIRMED.
        match self {
            Unconfirmed::Paste(Miss::BoxChanged) => "send not confirmed: paste (the input box changed)",
            Unconfirmed::Paste(Miss::NoChange) => "send not confirmed: paste (nothing showed)",
            Unconfirmed::Enter => "send not confirmed: enter",
        }
    }
}

/// What came of a send: its exit code, and what its screen checks found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Outcome {
    pub code: i32,
    /// The step not confirmed, with exit [`PASTE_UNSEEN`] or [`NO_TURN`].
    pub unconfirmed: Option<Unconfirmed>,
    /// A confirmed paste: true when the input box held all of the text and
    /// nothing else, or one paste placeholder whose line count fits it.
    /// False when Skiff did not see that, as in a scrolled input box.
    pub exact: Option<bool>,
}

impl Outcome {
    fn code(code: i32) -> Self {
        Outcome { code, unconfirmed: None, exact: None }
    }
}

/// Exit codes: 0 when sent and confirmed; 3 waiting, 4 a turn is open, 5 a
/// shell or unknown program in front, 6 done, 7 own session, 9 input after
/// the check. A refusal types nothing. skiffd decides 3, 4, 6 and 9 at the
/// moment it would type ([`Gate`]); Skiff reads no screen for them.
/// 11 ([`PASTE_UNSEEN`]): the paste did not show on the agent's screen, and
/// Enter was not pressed. 8 ([`NO_TURN`]): Enter went in, but no turn started.
/// After 11 or 8 the pane waits for the person.
pub async fn send(c: &Client, arg: &str, o: Send<'_>) -> Result<i32> {
    let all = c.list_sessions().await?;
    let s = resolve::session(&all, arg)?;
    send_to(c, s, o).await
}

/// [`send`] to a session from a list read just now: its `input_gen` guards
/// the paste and the Enter.
///
/// To a known agent, a send has two steps, each confirmed before the next:
/// the paste shows on the screen, then Enter starts a turn. Text in the input
/// box before the paste refuses nothing. It only limits what confirms the
/// paste: see [`empty_box`].
pub async fn send_to(c: &Client, s: &SessionInfo, o: Send<'_>) -> Result<i32> {
    Ok(send_to_outcome(c, s, o).await?.code)
}

/// [`send_to`], with what its screen checks found.
pub async fn send_to_outcome(c: &Client, s: &SessionInfo, o: Send<'_>) -> Result<Outcome> {
    let here = std::env::var("SKIFF_SESSION").ok().filter(|h| !h.is_empty());
    let caller_shell = std::env::var("SHELL").ok();
    if let Some((code, msg)) = refusal(s, here.as_deref(), o.shell, caller_shell.as_deref()) {
        eprintln!("skiff: {msg}");
        return Ok(Outcome::code(code));
    }
    let (enter, raw) = (o.enter, o.raw);
    // Only a known agent proves a turn by its state, and only its screen
    // shows the paste. A shell command can finish with no output.
    let agent = !raw && is_agent(s);
    let mut data = if o.stdin && o.text == ["-"] {
        let mut buf = Vec::new();
        std::io::stdin().read_to_end(&mut buf).context("read stdin")?;
        buf
    } else {
        o.text.join(" ").into_bytes()
    };
    let text = String::from_utf8_lossy(&data).into_owned();
    if !raw {
        data = enter_keys(&data);
    }
    // `--enter` presses Enter once. A newline at the end of the text, as a
    // heredoc or a file has, would only add a blank line before it.
    if enter {
        while data.last() == Some(&b'\r') || data.last() == Some(&b'\n') {
            data.pop();
        }
    }
    if agent {
        return agent_send_outcome(c, s, data, &text, enter, true).await;
    }
    // A paste, so the program keeps the text's newlines as text. skiffd
    // types it only if the session took no input since the list.
    if let Some(why) = c.submit_gated(&s.id, data, !raw, enter, s.input_gen, Gate::Ready).await? {
        let (code, msg) = refused(s, &why);
        eprintln!("skiff: {msg}");
        return Ok(Outcome::code(code));
    }
    Ok(Outcome::code(0))
}

/// Types `data` (the text `text` as keys) into the known agent `s`, from a
/// list read just now, in two confirmed steps: the paste shows on the
/// screen, then with `enter` a turn starts. The watcher's lines take the
/// same path. Returns `send`'s exit code: 0, a refusal by skiffd (3, 4, 6
/// or 9: see [`refused`]), [`PASTE_UNSEEN`] or [`NO_TURN`]. The last two set
/// the pane to need the person.
pub async fn agent_send(c: &Client, s: &SessionInfo, data: Vec<u8>, text: &str, enter: bool, notify: bool) -> Result<i32> {
    Ok(agent_send_outcome(c, s, data, text, enter, notify).await?.code)
}

/// [`agent_send`], with what its screen checks found.
pub async fn agent_send_outcome(c: &Client, s: &SessionInfo, data: Vec<u8>, text: &str, enter: bool, notify: bool) -> Result<Outcome> {
    let who = format!("{} ({})", resolve::display_name(s), print::short_id(&s.id));
    let (data_before, cols, rows) = peek::snapshot(c, &s.id).await?;
    let (before, cursor) = watch::rows_and_cursor(&data_before, cols, rows);
    let empty = empty_box(s, &data_before, cols, rows);
    // 1. The paste, alone. Enter waits for the screen to show it. skiffd
    // types it only into a session that can take a task now.
    let typed = !data.is_empty();
    if typed {
        if let Some(why) = c.submit_gated(&s.id, data, true, false, s.input_gen, Gate::Ready).await? {
            let (code, msg) = refused(s, &why);
            eprintln!("skiff: {msg}");
            return Ok(Outcome::code(code));
        }
    }
    let (pasted, after, exact) = if typed {
        match paste_shows(c, &s.id, &before, text, empty, cursor).await? {
            (Seen::Shown { rows, exact }, after) => (rows, after, Some(exact)),
            (Seen::Missed(miss), _) => {
                let what = match miss {
                    Miss::BoxChanged => "its screen changed, but it does not show the pasted text",
                    Miss::NoChange => "the pasted text did not show on its screen",
                };
                eprintln!("skiff: {who}: {what}. Enter was not pressed. Check its pane.");
                let step = Unconfirmed::Paste(miss);
                not_delivered(c, s, &who, notify, step).await;
                return Ok(Outcome { code: PASTE_UNSEEN, unconfirmed: Some(step), exact: None });
            }
        }
    } else {
        (Vec::new(), before, None)
    };
    let sent = |code, unconfirmed| Outcome { code, unconfirmed, exact };
    if !enter {
        return Ok(sent(0, None));
    }
    // 2. Enter. Listen before it, so no change falls before the listener.
    // After a paste, the paste's echo may read as work: only a prompt, or
    // input, stops the Enter. With no paste, the Enter is the whole send.
    let events = c.events();
    let gen = s.input_gen + u64::from(typed);
    let gate = if typed { Gate::NoPrompt } else { Gate::Ready };
    match c.submit_gated(&s.id, b"\r".to_vec(), false, false, gen, gate).await? {
        None => {}
        Some(why) if !typed => {
            let (code, msg) = refused(s, &why);
            eprintln!("skiff: {msg}");
            return Ok(Outcome::code(code));
        }
        Some(Refusal::Input) => {
            eprintln!("skiff: {who} took input after the paste. Enter was not pressed. The text can be in its input box. Check its pane.");
            not_delivered(c, s, &who, notify, Unconfirmed::Enter).await;
            return Ok(sent(NO_TURN, Some(Unconfirmed::Enter)));
        }
        // The pane's own wait or exit says why: a send's cause does not replace it.
        Some(why) => {
            let what = match why {
                Refusal::Waiting { .. } => "a prompt came up after the paste",
                _ => "its program exited after the paste",
            };
            eprintln!("skiff: {who}: {what}. Enter was not pressed. The text can be in its input box. Check its pane.");
            return Ok(sent(NO_TURN, Some(Unconfirmed::Enter)));
        }
    }
    if enter_took(c, &s.id, events, &pasted, &after).await? {
        return Ok(sent(0, None));
    }
    // Never press Enter again: it can submit twice or answer a menu.
    eprintln!("skiff: {who}: text sent, but no turn started. It can be in the input box. Check its pane.");
    not_delivered(c, s, &who, notify, Unconfirmed::Enter).await;
    Ok(sent(NO_TURN, Some(Unconfirmed::Enter)))
}

/// How long the paste has to show on the screen. A send goes on at the
/// first read that shows it.
const PASTE_WAIT: Duration = Duration::from_secs(5);
/// How long an agent has to start a turn after a confirmed paste and Enter.
const ENTER_WAIT: Duration = Duration::from_secs(10);
/// How often a send reads the screen while it waits.
const SCREEN_POLL: Duration = Duration::from_millis(250);

/// Reads the screen until the paste of `text` shows, or [`PASTE_WAIT`]
/// ends. Returns what the last read showed, and that screen. `empty`: see
/// [`paste_seen`].
async fn paste_shows(c: &Client, id: &str, before: &[String], text: &str, empty: bool, cursor: (usize, usize)) -> Result<(Seen, Vec<String>)> {
    let deadline = tokio::time::Instant::now() + PASTE_WAIT;
    loop {
        tokio::time::sleep(SCREEN_POLL).await;
        let (data, cols, rows) = peek::snapshot(c, id).await?;
        let (now, end) = watch::rows_and_cursor(&data, cols, rows);
        let mut seen = paste_seen(before, &now, text, empty);
        if seen == Seen::Missed(Miss::BoxChanged) {
            if let Some(rows) = expanded_box(before, cursor, &now, end, text) {
                seen = Seen::Shown { rows, exact: false };
            }
        }
        if matches!(seen, Seen::Shown { .. }) || tokio::time::Instant::now() >= deadline {
            return Ok((seen, now));
        }
    }
}

/// What a screen shows of a paste.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Seen {
    /// The screen shows the text. `rows`: the new rows that hold it, for
    /// the Enter step. `exact`: see [`Outcome::exact`].
    Shown { rows: Vec<String>, exact: bool },
    Missed(Miss),
}

/// How much of the text the input box must show, without spaces: enough to
/// tell it from a suggestion or a hint.
const HEAD: usize = 64;

/// The input box of Claude Code in `s` held nothing on this snapshot, taken
/// before a paste. Only then can a scrolled box confirm the paste: its hidden
/// rows could show a draft in front of the text.
///
/// [`SessionInfo::draft`] knows what a person typed. The screen also shows
/// text that a program left, as a send that stopped before its Enter. Claude
/// Code draws a suggestion in an empty box dim, and a draft or a paste
/// placeholder not: [`peek::render`] leaves the dim text out. False when the
/// box is not found.
pub(super) fn empty_box(s: &SessionInfo, data: &[u8], cols: u16, rows: u16) -> bool {
    let agent = s.foreground_program.as_deref().map(basename).unwrap_or("");
    if agent != CLAUDE || s.draft {
        return false;
    }
    let Some(range) = watch::input_box_rows(&watch::rows_of(data, cols, rows), agent) else { return false };
    let shown = peek::render(data, cols, rows, None, Some(agent));
    shown.get(range).is_some_and(|rows| solid(&rows.concat()) == "❯")
}

/// The agent whose dim suggestions are excluded by empty_box.
const CLAUDE: &str = "claude";

/// What `after` shows of the paste of `text`, against `before`. The start of
/// the text and a placeholder count anywhere on the screen, the same for
/// every program: Skiff looks for the change it caused, and needs no
/// knowledge of where a program draws its input.
///
/// Each screen is joined into one string without whitespace and box-drawing
/// characters, so a wrap at any column, an indent and a frame do not count;
/// the text is flattened the same way. The paste shows when the screen
/// holds the text's first [`HEAD`] characters more times than before, or
/// more paste placeholders than before. An input box that scrolled hides
/// the start: there, its end counts (see [`scrolled_rows`]), only with
/// `empty`, when Claude Code's box held nothing before (see [`empty_box`]).
///
/// `rows`: the new rows that hold a part of the text, or the placeholder.
/// `exact`: those rows, joined, are the text and no other new row holds
/// part of it twice; or the placeholder's count fits the text. Never for a
/// scrolled box: its hidden rows can hold other text.
pub(super) fn paste_seen(before: &[String], after: &[String], text: &str, empty: bool) -> Seen {
    let want = flat(text);
    let head: String = want.chars().take(HEAD).collect();
    let (was, now) = (flat_rows(before), flat_rows(after));
    let new = new_rows(before, after);
    let holds = !head.is_empty() && now.matches(head.as_str()).count() > was.matches(head.as_str()).count();
    let token = (placeholders(&now).len() > placeholders(&was).len()).then(|| new.iter().find_map(|r| placeholders(&flat(r)).into_iter().next())).flatten();
    if !holds && token.is_none() {
        if let Some(rows) = empty.then(|| scrolled_rows(after, &new, text, &was, &now)).flatten() {
            return Seen::Shown { rows, exact: false };
        }
        return Seen::Missed(if now != was { Miss::BoxChanged } else { Miss::NoChange });
    }
    // The rows the paste drew: a part of the text, or the placeholder.
    let part = |r: &String| {
        let f = flat(r);
        let f = unmarked(&f);
        !f.is_empty() && want.contains(f)
    };
    let mut rows: Vec<String> = match token {
        Some(_) if !holds => new.iter().filter(|r| !placeholders(&flat(r)).is_empty()).cloned().collect(),
        _ => new.iter().filter(|r| part(r)).cloned().collect(),
    };
    let joined: String = rows.iter().map(|r| unmarked(&flat(r)).to_string()).collect();
    let exact = (holds && joined == want) || token.is_some_and(|p| p.fits(text));
    if rows.is_empty() {
        rows = new;
    }
    Seen::Shown { rows, exact }
}

/// A single prompt row expanded between two rules. The cursor started at
/// the first input cell (a hint may follow it) and ended on the last row.
/// A draft after the cursor would leave extra text after the paste.
pub(super) fn expanded_box(
    before: &[String], cursor: (usize, usize), after: &[String], end: (usize, usize), text: &str,
) -> Option<Vec<String>> {
    let (line, col) = cursor;
    let top = line.checked_sub(1)?;
    let rule = before.get(top)?;
    let width = rule.chars().count();
    if width < 8 || !rule.chars().all(|c| c == '─') || before.get(line + 1)? != rule || after.get(top)? != rule {
        return None;
    }
    let prompt = before.get(line)?;
    let mark = prompt.chars().next()?;
    if col != 2 || !matches!(mark, '>' | '›' | '❯') || prompt.chars().nth(1).is_some_and(|c| !c.is_whitespace()) {
        return None;
    }
    let header = after.get(line)?;
    let label = header.strip_prefix(mark)?.strip_prefix(" ↑ ")?;
    let count = label.strip_suffix(" more lines").or_else(|| label.strip_suffix(" more line"))?;
    let hidden = count.parse::<usize>().ok()?;
    let (last, column) = end;
    if hidden == 0 || last <= line || after.get(last + 1)? != rule || after[last].chars().count() != column {
        return None;
    }
    let rows = &after[line + 1..=last];
    if rows.iter().any(|r| !r.is_empty() && !r.starts_with("  ")) || before.contains(header) {
        return None;
    }
    visible_suffix(rows, hidden, width - col, text, &flat_rows(before), &flat_rows(after))
}

/// The visible rows of Claude Code's input box that scrolled to the end of
/// the paste of `text`. Its top border counts the rows above them:
/// `─── ↑ 2 more ───`. All of this must hold:
///
/// - the last box on the screen has that count in its top border, and the
///   border is new. Its bottom border is a full rule: one with a count of
///   rows below (`─── ↓ 2 more ───`) does not show the end;
/// - all the visible rows, joined without whitespace, are the end of the
///   text, with [`HEAD`] characters or more that are not box-drawing;
/// - the screen holds the text's last [`HEAD`] characters more times than before;
/// - the rest of the text fits in the hidden rows. If it does not, a part is missing.
///
/// Skiff cannot read the hidden rows. A small part of the text that is
/// missing there, when the rest still fits the count, is not seen.
///
/// `was` and `now` are the flattened screens, `new` the new rows of `after`.
fn scrolled_rows(after: &[String], new: &[String], text: &str, was: &str, now: &str) -> Option<Vec<String>> {
    let range = watch::input_box_rows(after, CLAUDE)?;
    let (top, bottom) = (&after[range.start - 1], &after[range.end]);
    let hidden = watch::rows_above(top)?;
    let width = bottom.chars().count();
    if !new.contains(top) || width < top.chars().count() || !bottom.chars().all(|c| c == '─') {
        return None;
    }
    visible_suffix(&after[range], hidden, width, text, was, now)
}

fn visible_suffix(rows: &[String], hidden: usize, width: usize, text: &str, was: &str, now: &str) -> Option<Vec<String>> {
    let end: Vec<char> = flat(text).chars().collect();
    let tail: String = end[end.len().saturating_sub(HEAD)..].iter().collect();
    if tail.is_empty() || now.matches(tail.as_str()).count() <= was.matches(tail.as_str()).count() {
        return None;
    }
    // Box-drawing characters count here: this box has no frame at its sides,
    // so they are the text's.
    let (want, seen) = (solid(text), solid(&rows.concat()));
    let rest = want.strip_suffix(seen.as_str())?;
    let shown = flat(&seen).chars().count() >= HEAD && rest.chars().count() <= hidden.saturating_mul(width);
    shown.then(|| rows.iter().filter(|r| !flat(r).is_empty()).cloned().collect())
}

/// Each new occurrence of a non-blank row of `after`, in order: a row that
/// shows more times than on `before`, as many times as it shows more.
fn new_rows(before: &[String], after: &[String]) -> Vec<String> {
    let count = |rows: &[String], r: &String| rows.iter().filter(|x| *x == r).count();
    let mut out: Vec<String> = Vec::new();
    // From the bottom: the newest occurrences of a repeated row are the lower ones.
    for r in after.iter().rev() {
        if !flat(r).is_empty() && count(&out, r) < count(after, r).saturating_sub(count(before, r)) {
            out.push(r.clone());
        }
    }
    out.reverse();
    out
}

/// Rows joined as [`flat`].
fn flat_rows(rows: &[String]) -> String {
    rows.iter().map(|r| flat(r)).collect()
}

/// A flattened row without the prompt mark some programs start their input with.
fn unmarked(flat: &str) -> &str {
    flat.strip_prefix(['❯', '>', '›']).unwrap_or(flat)
}

/// The text without whitespace and box-drawing characters: what is left of
/// it however a program wraps, indents or frames it.
fn flat(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace() && !('\u{2500}'..='\u{259f}').contains(c)).collect()
}

/// The text without whitespace.
fn solid(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

/// A paste placeholder: Claude Code's `[Pasted text #1 +12 lines]`,
/// OpenCode's `[Pasted ~12 lines]`, Codex's `[Pasted Content 1200 chars]`,
/// pi's `[paste #1 +12 lines]` and `[paste #1 1200 chars]`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Placeholder {
    lines: Option<usize>,
    chars: Option<usize>,
    /// The char count follows a `#N` with no space left between them, as
    /// `[paste #1 1200 chars]` flattens to `#11200`: the count ends the digits.
    numbered: bool,
}

impl Placeholder {
    /// The count it shows fits `text`. Agents count lines in their own way:
    /// newlines with or without the last one, or lines.
    fn fits(self, text: &str) -> bool {
        let trimmed = text.trim_end_matches(['\r', '\n']);
        let newlines = |t: &str| t.matches('\n').count();
        match (self.lines, self.chars) {
            (Some(l), _) => (newlines(trimmed)..=newlines(text) + 1).contains(&l),
            (None, Some(c)) if self.numbered => {
                let digits = c.to_string();
                [text.chars().count(), trimmed.chars().count()].iter().any(|n| {
                    let n = n.to_string();
                    digits.len() > n.len() && digits.ends_with(&n)
                })
            }
            (None, Some(c)) => c == text.chars().count() || c == trimmed.chars().count(),
            (None, None) => false,
        }
    }
}

/// The paste placeholders in flattened screen text: each `[Pasted …]` or
/// `[paste #…]`.
fn placeholders(flat: &str) -> Vec<Placeholder> {
    let low = flat.to_lowercase();
    let mut out = Vec::new();
    let mut rest = low.as_str();
    while let Some(at) = rest.find("[paste") {
        rest = &rest[at + 1..];
        let Some(end) = rest.find(']') else { break };
        let inner = &rest[..end];
        let numbered = inner.starts_with("paste#");
        if !inner.contains('[') && (numbered || inner.starts_with("pasted")) {
            let count = |unit: &str| {
                let at = inner.find(unit)?;
                let digits: String = inner[..at].chars().rev().take_while(char::is_ascii_digit).collect::<Vec<_>>().into_iter().rev().collect();
                digits.parse().ok()
            };
            out.push(Placeholder { lines: count("line"), chars: count("char"), numbered });
        }
    }
    out
}

/// True when a turn starts within [`ENTER_WAIT`] after Enter: the session
/// leaves idle, its program reports work (OSC 7501), or the rows that showed
/// the paste leave the screen. An exit or a removal also counts.
async fn enter_took(
    c: &Client,
    id: &str,
    mut events: tokio::sync::broadcast::Receiver<skiff_core::protocol::Event>,
    pasted: &[String],
    after: &[String],
) -> Result<bool> {
    use skiff_core::protocol::Event;
    use tokio::sync::broadcast::error::RecvError;
    let deadline = tokio::time::Instant::now() + ENTER_WAIT;
    let mut poll = tokio::time::interval(SCREEN_POLL);
    poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    poll.tick().await;
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => break,
            e = events.recv() => match e {
                Ok(Event::State { session, state }) if session == id && state != SessionState::Idle => return Ok(true),
                Ok(Event::SessionUpdated { session }) if session.id == id && reports_work(&session) => return Ok(true),
                Ok(Event::Exit { session, .. } | Event::SessionRemoved { session }) if session == id => return Ok(true),
                Ok(_) => {}
                Err(RecvError::Lagged(_)) => {
                    if !still_idle(c, id).await? {
                        return Ok(true);
                    }
                }
                Err(RecvError::Closed) => bail!("skiffd closed the connection"),
            },
            _ = poll.tick(), if !pasted.is_empty() => {
                if paste_left(after, &watch::read_rows(c, id).await?, pasted) {
                    return Ok(true);
                }
            }
        }
    }
    // The Enter can start work before the listener reads it. Read the state.
    Ok(!still_idle(c, id).await?)
}

/// The program in front reports work now (OSC 7501).
fn reports_work(s: &SessionInfo) -> bool {
    s.program_status.as_ref().is_some_and(|p| p.state == "working" && !p.ended)
}

/// A row that showed the paste shows fewer times on `now` than on `after`:
/// the text left the input box.
pub(super) fn paste_left(after: &[String], now: &[String], pasted: &[String]) -> bool {
    let count = |rows: &[String], r: &String| rows.iter().filter(|x| *x == r).count();
    pasted.iter().any(|r| count(now, r) < count(after, r))
}

/// A send that did not deliver: the pane waits for the person with the
/// failed step as its cause, and the desktop says so. Best effort: an older
/// skiffd has no request for it.
async fn not_delivered(c: &Client, s: &SessionInfo, who: &str, notify: bool, step: Unconfirmed) {
    if let Err(e) = c.needs_you(&s.id, step.cause()).await {
        eprintln!("skiff: cannot set {who} to need you: {e:#}");
    }
    if notify {
        watch::desktop_notify(&format!("{who} needs you"), &format!("{}. Check its pane.", upper_first(step.cause())));
    }
}

fn upper_first(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// The program in front is an agent Skiff knows. The daemon names a known
/// agent by its id ("claude", "codex"...), whatever binary runs it.
pub fn is_agent(s: &SessionInfo) -> bool {
    let prog = s.foreground_program.as_deref().map(basename).unwrap_or("");
    skiff_core::project::KNOWN_AGENTS.iter().any(|(id, _)| *id == prog)
}

async fn still_idle(c: &Client, id: &str) -> Result<bool> {
    let all = c.list_sessions().await?;
    Ok(all.iter().any(|s| s.id == id && s.state == SessionState::Idle))
}

/// Newlines as the Enter key sends them: `\r`.
pub fn enter_keys(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        match data[i] {
            b'\r' if data.get(i + 1) == Some(&b'\n') => {
                out.push(b'\r');
                i += 1;
            }
            b'\n' => out.push(b'\r'),
            b => out.push(b),
        }
        i += 1;
    }
    out
}
