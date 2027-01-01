//! Settings › Open with. The selected Host's daemon checks executable names.
//! Desktop entries supply additional choices on this computer.
use crate::i18n;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use gpui::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement, PathPromptOptions, Pixels, Point,
    Styled, Window, div, px,
};
use skiff_core::{
    config::{self, Open, OpenCommand},
    shell::shell_quote,
};

use super::kit::{Btn, Col};
use crate::i18n::{fill, tr};
use crate::{Workspace, inputs::OptionRow};

/// `.set-row`: the label, the command, where it opens.
const COLS: [Col; 3] = [Col::W(200.), Col::Grow, Col::W(380.)];

/// The `[open]` keys in the order of the rows, with their labels.
const ROWS: [(&str, &str); 5] = [
    ("diff", "settings.open.diff"),
    ("text", "settings.open.text"),
    ("markdown", "settings.open.markdown"),
    ("html", "settings.open.html"),
    ("image", "settings.open.image"),
];

/// The command field of a row, and a pick in its list: the `[open]` key follows.
const CMD: &str = "set.open.cmd.";
const PICK: &str = "set.open.pick.";

/// One thing a row can pick. `command` is what `[open]` stores, unless `run`
/// is set: then `[open.commands]` stores `run`.
#[derive(Clone)]
struct Choice {
    label: String,
    command: String,
    run: Option<OpenCommand>,
}

/// One row's list. `peek`: terminal tools. `apps`: a window of their own.
#[derive(Default)]
struct Found {
    peek: Vec<Choice>,
    apps: Vec<Choice>,
}

type Paths = BTreeMap<String, Option<String>>;
type Choices = BTreeMap<&'static str, Found>;

/// What the page keeps while Settings is open.
#[derive(Default)]
pub struct State {
    /// `[open]` of client.toml. None until the first read ends.
    open: Option<Open>,
    /// What each row can pick on this Host.
    found: Choices,
    /// The read of `found` started.
    asked: bool,
    /// The error of the last pick, under the rows.
    error: Option<String>,
    /// A typed command that was not saved: the row's key, the text, and why.
    field_errors: Vec<(&'static str, String, String)>,
}

/// One change of a row.
enum Write {
    /// A command line, and whether it opens in the peek. None: the default.
    Line(Option<String>, bool),
    /// A program that Skiff runs with no shell.
    Run(OpenCommand),
    /// A program from the file picker, by its path.
    App(String),
}

fn fail(e: anyhow::Error) -> String {
    format!("{e:#}")
}

/// The `[open]` key of a row as the constant the page holds.
fn row_key(key: &str) -> Option<&'static str> {
    ROWS.iter().map(|r| r.0).find(|k| *k == key)
}

/// What an empty field means: the words of the default.
fn default_label(key: &str) -> &'static str {
    if key == "diff" {
        tr("settings.open.gitDiff")
    } else {
        tr("settings.open.defaultApp")
    }
}

/// The command line `[open]` holds for a key. Empty: none.
fn line_of<'a>(o: &'a Open, key: &str) -> &'a str {
    let line = match key {
        "diff" => &o.diff,
        "text" => &o.text,
        "markdown" => &o.markdown,
        "html" => &o.html,
        _ => &o.image,
    };
    line.as_deref().unwrap_or_default()
}

/// `quoteWord`: one word as the command field shows it.
fn quote_word(w: &str) -> String {
    if !w.is_empty()
        && !w
            .chars()
            .any(|c| c.is_whitespace() || c == '\'' || c == '"')
    {
        w.to_owned()
    } else if w.contains('\'') {
        format!("\"{w}\"")
    } else {
        format!("'{w}'")
    }
}

/// `runLine`: a program as it runs, after the Git it reads from when it has Git options.
fn run_line(r: &OpenCommand) -> String {
    let words = |list: &[String]| {
        list.iter()
            .map(|w| quote_word(w))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut line = String::new();
    if !r.git_args.is_empty() {
        line = format!("git diff {} {{target}} | ", words(&r.git_args));
    }
    line.push_str(&quote_word(&r.program));
    if !r.args.is_empty() {
        line.push(' ');
        line.push_str(&words(&r.args));
    }
    line
}

/// What the row's field shows: the program, else the command line.
fn shown(o: &Open, key: &str) -> String {
    match o.commands.get(key) {
        Some(run) => run_line(run),
        None => line_of(o, key).to_owned(),
    }
}

/// The text of a choice as the field shows it.
fn choice_text(c: &Choice) -> String {
    match &c.run {
        Some(run) => run_line(run),
        None => c.command.clone(),
    }
}

/// The row has this choice now. No choice: the default.
fn is_picked(o: &Open, key: &str, c: Option<&Choice>) -> bool {
    let (run, line) = (o.commands.get(key), line_of(o, key));
    match (c, run) {
        (None, None) => line.is_empty(),
        (Some(c), Some(run)) => c
            .run
            .as_ref()
            .is_some_and(|r| r.program == run.program && r.args == run.args),
        (Some(c), None) => c.run.is_none() && c.command == line,
        (None, Some(_)) => false,
    }
}

/// Where the row opens. A diff runs in the peek unless the pick is an app
/// with a window. An image always opens in an app. A program's own place
/// wins over the peek list.
fn in_peek(o: &Open, list: &Found, key: &str) -> bool {
    if key == "diff" {
        return !list.apps.iter().any(|c| c.command == line_of(o, key));
    }
    if key == "image" {
        return false;
    }
    skiff_core::open::in_peek(o, key)
}

/// The signs a shell reads. Skiff runs the program with no shell, so a word that is only one of them is a fault.
const SHELL_SIGNS: [&str; 9] = ["|", "||", "&", "&&", ";", "<", ">", ">>", "2>"];

/// `commandWords`: the command field as words. Spaces part them, and single
/// or double quotes group. The error is the line to show.
fn command_words(line: &str) -> Result<Vec<String>, String> {
    let mut words: Vec<String> = Vec::new();
    let mut word: Option<String> = None;
    let mut quote: Option<char> = None;
    for c in line.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => word.get_or_insert_with(String::new).push(c),
            None if c == '\'' || c == '"' => {
                quote = Some(c);
                word.get_or_insert_with(String::new);
            }
            None if c.is_whitespace() => {
                if let Some(w) = word.take() {
                    words.push(w);
                }
            }
            None => word.get_or_insert_with(String::new).push(c),
        }
    }
    if quote.is_some() {
        return Err(tr("settings.open.cmdQuote").into());
    }
    words.extend(word);
    if words.first().is_none_or(|w| w.trim().is_empty()) {
        return Err(tr("settings.open.cmdEmpty").into());
    }
    if let Some(sign) = words.iter().find(|w| SHELL_SIGNS.contains(&w.as_str())) {
        return Err(fill(tr("settings.open.cmdShell"), &[("sign", sign)]));
    }
    Ok(words)
}

/// The characters a shell reads outside single quotes.
const SHELL_CHARS: &str = ";&<>()$`\\*?[#~|\n";

/// `shellLine`: a saved command line needs the shell.
fn shell_line(line: &str) -> bool {
    let mut quote: Option<char> = None;
    for c in line.chars() {
        match quote {
            Some('\'') => {
                if c == '\'' {
                    quote = None;
                }
            }
            Some(_) => {
                if c == '"' {
                    quote = None;
                } else if "$`\\".contains(c) {
                    return true;
                }
            }
            None if c == '\'' || c == '"' => quote = Some(c),
            None => {
                if SHELL_CHARS.contains(c) {
                    return true;
                }
            }
        }
    }
    false
}

/// Typed text as a change: empty is the default, a choice's text is the
/// choice, else a program, or a shell line where the row has one.
fn typed(o: &Open, list: &Found, key: &str, line: &str) -> Result<Write, String> {
    if line.is_empty() {
        return Ok(Write::Line(None, false));
    }
    let all = list
        .peek
        .iter()
        .map(|c| (c, true))
        .chain(list.apps.iter().map(|c| (c, false)));
    for (c, peek) in all {
        if choice_text(c) == line {
            return Ok(match &c.run {
                Some(run) => Write::Run(run.clone()),
                None => Write::Line(Some(c.command.clone()), peek),
            });
        }
    }
    if key == "diff"
        && let Some((git, renderer)) = skiff_core::open::patch_pipeline(line)
        && let Some((program, args)) = renderer.split_first()
    {
        return Ok(Write::Run(OpenCommand {
            program: program.clone(),
            args: args.to_vec(),
            opens: None,
            git_args: git,
        }));
    }
    let run = o.commands.get(key);
    let opens = match run.and_then(|r| r.opens.clone()) {
        Some(opens) => opens,
        None if in_peek(o, list, key) => "peek".to_owned(),
        None => "app".to_owned(),
    };
    if run.is_none() && shell_line(line_of(o, key)) && shell_line(line) {
        return Ok(Write::Line(Some(line.to_owned()), opens == "peek"));
    }
    let mut words = command_words(line)?;
    let program = words.remove(0);
    Ok(Write::Run(OpenCommand {
        program,
        args: words,
        opens: (key != "diff" && key != "image").then_some(opens),
        git_args: Vec::new(),
    }))
}

/// Compare just this row so another client's edits to other rows can stand.
#[derive(PartialEq)]
struct SavedRow<'a> {
    line: &'a str,
    run: Option<&'a OpenCommand>,
    peek: bool,
}

fn saved_row<'a>(open: &'a Open, key: &str) -> SavedRow<'a> {
    SavedRow {
        line: line_of(open, key),
        run: open.commands.get(key),
        peek: open.peek.iter().any(|k| k == key),
    }
}

fn check_row(key: &str, expected: SavedRow<'_>) -> Result<(), String> {
    let current = config::client::load().map_err(fail)?;
    if saved_row(&current.open, key) != expected {
        return Err(i18n::local(
            "This setting changed. Reopen Open with.",
            "Este ajuste cambió. Vuelve a abrir Abrir con.",
            "此设置已更改。请重新打开“打开方式”。",
        )
        .to_owned());
    }
    if expected.run.is_none() {
        return Ok(());
    }

    // The setters replace the command table. The typed read omits unknown
    // fields, so check the source before replacing or removing a program.
    let path = if current.schema == 0 {
        config::config_path()
    } else {
        config::client::path()
    };
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let doc = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|e| e.to_string())?;
    if let Some(row) = doc
        .get("open")
        .and_then(|o| o.get("commands"))
        .and_then(|c| c.get(key))
        .and_then(|r| r.as_table_like())
        && let Some((field, _)) = row
            .iter()
            .find(|(name, _)| !matches!(*name, "program" | "args" | "opens" | "git_args" | "input"))
    {
        let error = i18n::local("Unknown setting", "Ajuste desconocido", "未知设置");
        return Err(format!("{error} [open.commands.{key}] {field}"));
    }
    Ok(())
}

/// A line and its peek flag use separate shared setters. Check for a
/// replacement command before the second write.
fn save_line(key: &str, command: Option<&str>, peek: bool, expected: &Open) -> Result<(), String> {
    let before = saved_row(expected, key);
    let old_peek = before.peek;
    check_row(key, before)?;
    config::set_open(key, command).map_err(fail)?;
    if config::open_has_peek_setting(key) && old_peek != peek {
        let after = SavedRow {
            line: command.unwrap_or_default(),
            run: None,
            peek: old_peek,
        };
        check_row(key, after)?;
        config::set_open_peek(key, peek).map_err(fail)?;
    }
    Ok(())
}

/// Writes one change of a row, then reads `[open]` again.
fn apply(
    key: &str,
    write: &Write,
    expected: &Open,
    lookup: impl FnOnce(Vec<String>) -> Paths,
) -> Result<Open, String> {
    match write {
        Write::Line(command, peek) => {
            let command = command.as_deref().map(str::trim).filter(|c| !c.is_empty());
            save_line(key, command, *peek, expected)?;
        }
        Write::Run(run) => {
            let program = run.program.trim();
            if !program.is_empty()
                && matches!(lookup(vec![program.to_owned()]).get(program), Some(None))
            {
                return Err(fill(
                    tr("settings.open.cmdMissing"),
                    &[("program", program)],
                ));
            }
            check_row(key, saved_row(expected, key))?;
            config::set_open_command(key, Some(run)).map_err(fail)?;
        }
        Write::App(path) => {
            // A diff app takes what Git compares as arguments.
            let mut command = command_for_app(path);
            if key == "diff" {
                command.push_str(" {target}");
            }
            save_line(key, Some(&command), false, expected)?;
        }
    }
    read()
}

/// `[open]` as client.toml has it now.
fn read() -> Result<Open, String> {
    config::client::load().map(|c| c.open).map_err(fail)
}

// ---- What this computer has ----

/// The diff renderers Skiff runs itself, with the patch on their input: label, program.
const RENDERERS: &[(&str, &str)] = &[("delta", "delta")];

/// The terminal tools Skiff knows: row, label, program, command.
const TOOLS: &[(&str, &str, &str, &str)] = &[
    (
        "diff",
        "difftastic",
        "difft",
        "git -c diff.external=difft diff {target}",
    ),
    ("text", "nvim", "nvim", "nvim"),
    ("text", "vim", "vim", "vim"),
    ("text", "Helix", "hx", "hx"),
    ("text", "nano", "nano", "nano"),
    ("text", "micro", "micro", "micro"),
    ("text", "less", "less", "less"),
    ("markdown", "glow", "glow", "glow -p"),
    ("markdown", "nvim", "nvim", "nvim"),
    ("markdown", "vim", "vim", "vim"),
    ("markdown", "less", "less", "less"),
    ("html", "w3m", "w3m", "w3m"),
    ("html", "lynx", "lynx", "lynx"),
];

/// The diff apps with a window of their own, on PATH: label, program, command.
const DIFF_APPS: &[(&str, &str, &str)] = &[
    (
        "Meld",
        "meld",
        "git difftool --no-prompt --tool=meld {target}",
    ),
    (
        "KDiff3",
        "kdiff3",
        "git difftool --no-prompt --tool=kdiff3 {target}",
    ),
];

/// One app of a `.desktop` file and the rows it opens.
struct App {
    choice: Choice,
    keys: BTreeSet<&'static str>,
    /// `Terminal=true`: it needs the peek.
    terminal: bool,
}

/// What each row can pick: the terminal tools on the PATH, the diff apps,
/// and the apps that say they open a kind of file.
fn choices(local: bool, lookup: impl FnOnce(Vec<String>) -> Paths) -> Choices {
    let apps = if local && !cfg!(target_os = "macos") {
        desktop_entries(&dirs::home_dir().unwrap_or_default())
            .into_iter()
            .filter(|app| !app.keys.is_empty())
            .collect()
    } else {
        Vec::new()
    };
    let desktop_program = |app: &App| {
        skiff_core::open::program_words(&app.choice.command).map(|words| words[0].clone())
    };
    let names: BTreeSet<_> = RENDERERS
        .iter()
        .map(|r| r.1)
        .chain(TOOLS.iter().map(|t| t.2))
        .chain(DIFF_APPS.iter().map(|a| a.1))
        .map(str::to_owned)
        .chain(apps.iter().filter_map(desktop_program))
        .collect();
    let paths = lookup(names.into_iter().collect());
    let found = |name: &str| matches!(paths.get(name), Some(Some(_)));
    let mut out: Choices = ROWS.iter().map(|r| (r.0, Found::default())).collect();
    for (label, program) in RENDERERS {
        if found(program) {
            let run = OpenCommand {
                program: (*program).into(),
                args: Vec::new(),
                opens: None,
                git_args: Vec::new(),
            };
            out.entry("diff").or_default().peek.push(Choice {
                label: (*label).into(),
                command: (*program).into(),
                run: Some(run),
            });
        }
    }
    for (key, label, program, command) in TOOLS {
        if found(program) {
            out.entry(*key).or_default().peek.push(Choice {
                label: (*label).into(),
                command: (*command).into(),
                run: None,
            });
        }
    }
    for (label, program, command) in DIFF_APPS {
        if found(program) {
            out.entry("diff").or_default().apps.push(Choice {
                label: (*label).into(),
                command: (*command).into(),
                run: None,
            });
        }
    }
    for app in apps {
        if !desktop_program(&app).is_some_and(|name| matches!(paths.get(&name), Some(None))) {
            add_app(&mut out, app);
        }
    }
    for row in out.values_mut() {
        row.apps.sort_by_key(|c| c.label.to_lowercase());
        row.apps.dedup_by(|a, b| a.command == b.command);
    }
    out
}

/// What `[open]` stores for a program from the file picker. A macOS app is a
/// folder, so `open` starts it.
fn command_for_app(path: &str) -> String {
    if cfg!(target_os = "macos") && path.ends_with(".app") {
        format!("open -a {}", shell_quote(path))
    } else {
        shell_quote(path)
    }
}

fn add_app(out: &mut Choices, app: App) {
    for key in &app.keys {
        let row = out.entry(*key).or_default();
        if app.terminal {
            // A tool the table lists already shows once.
            let program = app.choice.command.split_whitespace().next().unwrap_or("");
            if !row
                .peek
                .iter()
                .any(|c| c.command.split_whitespace().next() == Some(program))
            {
                row.peek.push(app.choice.clone());
            }
        } else {
            row.apps.push(app.choice.clone());
        }
    }
}

/// The rows a `.desktop` file's MIME types open.
fn keys_for_mime(types: &str) -> BTreeSet<&'static str> {
    let mut keys = BTreeSet::new();
    for m in types.split(';').map(str::trim) {
        match m {
            "text/plain" => {
                keys.insert("text");
                keys.insert("markdown");
            }
            "text/markdown" | "text/x-markdown" => {
                keys.insert("markdown");
            }
            "text/html" => {
                keys.insert("html");
            }
            m if m.starts_with("image/") => {
                keys.insert("image");
            }
            _ => {}
        }
    }
    keys
}

/// A `.desktop` file's `[Desktop Entry]`: its app, when it shows in menus.
/// The first file code (`%f`, `%U`) becomes `{path}`. Other codes go.
fn parse_entry(text: &str) -> Option<App> {
    let (mut name, mut exec, mut mime, mut terminal) = (None, None, "", false);
    let mut in_entry = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        match (k.trim(), v.trim()) {
            ("Type", t) if t != "Application" => return None,
            ("NoDisplay" | "Hidden", "true") => return None,
            ("Name", v) => name = Some(v),
            ("Exec", v) => exec = Some(v),
            ("MimeType", v) => mime = v,
            ("Terminal", "true") => terminal = true,
            _ => {}
        }
    }
    let keys = keys_for_mime(mime);
    let mut placed = false;
    let mut command = Vec::new();
    for word in exec?.split_whitespace() {
        match word {
            "%f" | "%F" | "%u" | "%U" if !placed => {
                placed = true;
                command.push("{path}");
            }
            w if w.len() == 2 && w.starts_with('%') => {}
            w => command.push(w),
        }
    }
    if command.is_empty() {
        return None;
    }
    Some(App {
        choice: Choice {
            label: name?.into(),
            command: command.join(" "),
            run: None,
        },
        keys,
        terminal,
    })
}

/// The apps of the `applications` folders, the user's first, as the XDG spec orders them.
fn desktop_entries(home: &Path) -> Vec<App> {
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share"));
    let data_dirs = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let roots = std::iter::once(data_home).chain(data_dirs.split(':').map(PathBuf::from));
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for root in roots {
        let Ok(dir) = std::fs::read_dir(root.join("applications")) else {
            continue;
        };
        for entry in dir.flatten() {
            let name = entry.file_name();
            // The first file with an id wins, so the user's copy can hide or replace a system one.
            if !name.to_string_lossy().ends_with(".desktop") || !seen.insert(name) {
                continue;
            }
            if let Some(app) = std::fs::read_to_string(entry.path())
                .ok()
                .as_deref()
                .and_then(parse_entry)
            {
                out.push(app);
            }
        }
    }
    out
}

/// Resolve the directory only. Several app names can link to the same launcher.
fn same_program(a: &str, b: &str, resolve: &mut impl FnMut(&str) -> Option<PathBuf>) -> bool {
    if a == b {
        return true;
    }
    if Path::new(a).file_name() != Path::new(b).file_name() {
        return false;
    }
    let mut directory = |name: &str| {
        let path = if name.contains('/') {
            PathBuf::from(name)
        } else {
            resolve(name)?
        };
        path.parent()?.canonicalize().ok()
    };
    directory(a).is_some_and(|dir| directory(b) == Some(dir))
}

impl Workspace {
    /// Missing entries mean unknown. Only an explicit null marks a program missing.
    pub(crate) fn program_lookup(
        &self,
    ) -> impl FnOnce(Vec<String>) -> Paths + Send + 'static + use<> {
        let rt = self.rt.clone();
        let local = !self.remote();
        let client = self.connection.client.clone();
        let host = self.host_can(skiff_host_api::Capability::program_paths());
        let supported = self.connection.protocol >= skiff_core::RESOLVE_PROGRAMS_PROTOCOL;
        move |names| {
            if !supported || names.is_empty() {
                return Paths::new();
            }
            rt.block_on(async move {
                if local {
                    client.resolve_programs(names).await.unwrap_or_default()
                } else if let Some(host) = host {
                    skiff_client::host::data::resolve_programs(&host, names)
                        .await
                        .unwrap_or_default()
                } else {
                    Paths::new()
                }
            })
        }
    }

    /// As in the desktop client, only a known windowed program can leave
    /// successful output hidden. A terminal entry wins over an app entry.
    pub(crate) fn opens_window(script: &str, lookup: impl FnOnce(Vec<String>) -> Paths) -> bool {
        use skiff_core::open::{is_opener, program_words};

        let Some(words) = program_words(script) else {
            return false;
        };
        if is_opener(&words[0]) {
            return true;
        }
        if cfg!(target_os = "macos") {
            return false;
        }
        // Only entries with the same file name can match. Resolve that name once.
        let mut paths = Paths::new();
        let mut lookup = Some(lookup);
        let mut resolve = |name: &str| {
            if let Some(lookup) = lookup.take() {
                paths = lookup(vec![name.to_owned()]);
            }
            paths.get(name)?.as_ref().map(PathBuf::from)
        };
        let mut found = false;
        for app in desktop_entries(&dirs::home_dir().unwrap_or_default()) {
            let Some(entry) = program_words(&app.choice.command) else {
                continue;
            };
            if !same_program(&entry[0], &words[0], &mut resolve) {
                continue;
            }
            // A shared launcher can name the app in its arguments.
            let mut args = words[1..].iter().filter(|w| !w.starts_with('-'));
            let matches = entry[1..]
                .iter()
                .take_while(|w| w.as_str() != "{path}" && !w.starts_with("@@"))
                .filter(|w| !w.starts_with('-'))
                .all(|word| args.next() == Some(word));
            if matches {
                if app.terminal {
                    return false;
                }
                found = true;
            }
        }
        found
    }

    /// Read the saved commands when shown. Discover choices once per connection.
    pub fn open_open_with(&mut self, shown: bool, cx: &mut Context<Self>) {
        if !shown {
            return;
        }
        if let Some(s) = &mut self.settings {
            s.open_with.field_errors.clear();
        }
        self.open_fields(None);
        let ask = self
            .settings
            .as_mut()
            .is_some_and(|s| !std::mem::replace(&mut s.open_with.asked, true));
        self.bg(cx, read, |this, result, _| {
            if this.hosts.background {
                return;
            }
            if let Some(s) = &mut this.settings {
                match result {
                    Ok(open) => {
                        s.open_with.open = Some(open);
                        s.open_with.error = None;
                    }
                    Err(e) => {
                        s.open_with.open = None;
                        s.open_with.error = Some(e);
                    }
                }
            }
            this.open_fields(None);
        });
        if ask {
            let lookup = self.program_lookup();
            let local = !self.remote();
            self.bg(
                cx,
                move || choices(local, lookup),
                |this, found, _| {
                    if !this.hosts.background
                        && let Some(s) = &mut this.settings
                    {
                        s.open_with.found = found;
                    }
                },
            );
        }
    }

    /// One command field for each row, with what runs. A field with an error keeps its typed text.
    /// A list pick replaces the text even when the command still has the keys.
    fn open_fields(&mut self, picked: Option<&str>) {
        let Some(s) = &self.settings else {
            return;
        };
        let Some(o) = &s.open_with.open else {
            return;
        };
        let texts: Vec<(&'static str, String)> = ROWS
            .iter()
            .filter(|r| !s.open_with.field_errors.iter().any(|e| e.0 == r.0))
            .map(|r| (r.0, shown(o, r.0)))
            .collect();
        for (key, text) in texts {
            let field = format!("{CMD}{key}");
            if picked == Some(key) && self.input_focused(&field) {
                self.input_put(&field, &text);
            } else {
                self.input_set(&field, &text, false);
            }
        }
    }

    /// Saves one change of a row. `typed`: the text of the row's field, which
    /// takes the error. A pick's error goes under the rows.
    fn edit_open(
        &mut self,
        key: &'static str,
        write: Write,
        typed: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if typed.is_none()
            && let Some(s) = &mut self.settings
        {
            s.open_with.error = None;
        }
        let Some(expected) = self
            .settings
            .as_ref()
            .and_then(|s| s.open_with.open.clone())
        else {
            return;
        };
        // Keep any new edit made while the pick is being saved.
        let field = format!("{CMD}{key}");
        let before = (typed.is_none() && self.input_focused(&field))
            .then(|| self.input_text(&field).to_owned());
        let lookup = self.program_lookup();
        self.bg(
            cx,
            move || apply(key, &write, &expected, lookup),
            move |this, result: Result<Open, String>, _| {
                if this.hosts.background {
                    return;
                }
                if let Some(s) = &mut this.settings {
                    let state = &mut s.open_with;
                    state.field_errors.retain(|e| e.0 != key);
                    match (result, typed) {
                        (Ok(open), _) => {
                            state.open = Some(open);
                            state.error = None;
                        }
                        (Err(e), Some(text)) => state.field_errors.push((key, text, e)),
                        (Err(e), None) => state.error = Some(e),
                    }
                }
                let unchanged = before.as_deref() == Some(this.input_text(&field));
                this.open_fields(unchanged.then_some(key));
            },
        );
    }

    /// A row's field gave up the keys: its text is the row's command.
    pub fn commit_open_with(&mut self, key: &str, text: &str, cx: &mut Context<Self>) {
        let Some(key) = key.strip_prefix(CMD).and_then(row_key) else {
            return;
        };
        let line = text.trim();
        let Some(s) = &mut self.settings else {
            return;
        };
        let state = &mut s.open_with;
        // The text that failed last is not tried again.
        if state.field_errors.iter().any(|e| e.0 == key && e.1 == line) {
            return;
        }
        let Some(o) = &state.open else {
            return;
        };
        if line == shown(o, key).trim() {
            state.field_errors.retain(|e| e.0 != key);
            return self.open_fields(None);
        }
        let empty = Found::default();
        let change = typed(o, state.found.get(key).unwrap_or(&empty), key, line);
        match change {
            Ok(write) => self.edit_open(key, write, Some(line.to_owned()), cx),
            Err(e) => {
                state.field_errors.retain(|e| e.0 != key);
                state.field_errors.push((key, line.to_owned(), e));
            }
        }
    }

    /// A pick in a row's list: the default, a tool or an app found here.
    pub fn pick_open_with(&mut self, key: &str, value: &str, cx: &mut Context<Self>) {
        let Some(key) = key.strip_prefix(PICK).and_then(row_key) else {
            return;
        };
        let Some(s) = &mut self.settings else {
            return;
        };
        let state = &mut s.open_with;
        // The field shows what is saved, with no error.
        state.field_errors.retain(|e| e.0 != key);
        let Some(o) = &state.open else {
            return;
        };
        let choice = match value.split_once(':') {
            Some(("peek", at)) => state.found.get(key).and_then(|l| {
                at.parse::<usize>()
                    .ok()
                    .and_then(|i| l.peek.get(i))
                    .map(|c| (c, true))
            }),
            Some(("apps", at)) => state.found.get(key).and_then(|l| {
                at.parse::<usize>()
                    .ok()
                    .and_then(|i| l.apps.get(i))
                    .map(|c| (c, false))
            }),
            _ => None,
        };
        if choice.is_none() && value != "default" {
            return;
        }
        if is_picked(o, key, choice.map(|c| c.0)) {
            return self.open_fields(Some(key));
        }
        let write = match choice {
            Some((c, peek)) => match &c.run {
                Some(run) => Write::Run(run.clone()),
                None => Write::Line(Some(c.command.clone()), peek),
            },
            None => Write::Line(None, false),
        };
        self.open_fields(Some(key));
        self.edit_open(key, write, None, cx);
    }

    /// Choose app…: the program comes from the system's file picker. It opens in a window of its own.
    fn choose_open_app(&mut self, key: &'static str, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let path = paths
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .and_then(|paths| paths.into_iter().next());
            let _ = this.update(cx, |view, cx| {
                if !view
                    .settings
                    .as_ref()
                    .is_some_and(|s| s.tab == super::Tab::OpenWith)
                {
                    return;
                }
                view.input_focus = Some(format!("{CMD}{key}"));
                if let Some(path) = path {
                    view.edit_open(key, Write::App(path.display().to_string()), None, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn open_command_row(field: &str) -> Option<&'static str> {
        let key = field.strip_prefix(CMD)?;
        ROWS.iter().find(|r| r.0 == key).map(|r| tr(r.1))
    }

    pub(crate) fn browse_contains(&self, field: &str, at: Point<Pixels>) -> bool {
        field
            .strip_prefix(CMD)
            .is_some_and(|key| self.choice_trigger_contains(&format!("browse:{key}"), at))
    }

    pub(crate) fn choice_trigger_contains(&self, field: &str, at: Point<Pixels>) -> bool {
        self.settings
            .as_ref()
            .and_then(|s| s.stops.place(field))
            .is_some_and(|b| b.contains(&at))
    }

    pub(crate) fn command_options(&self, field: &str) -> Option<Vec<OptionRow>> {
        let key = row_key(field.strip_prefix(CMD)?)?;
        let s = self
            .settings
            .as_ref()
            .filter(|s| s.tab == super::Tab::OpenWith)?;
        let o = s.open_with.open.as_ref()?;
        let mut rows = vec![OptionRow {
            label: default_label(key).into(),
            value: "default".into(),
            hint: String::new(),
            selected: is_picked(o, key, None),
            ..Default::default()
        }];
        if let Some(list) = s.open_with.found.get(key) {
            for (kind, group, choices) in [
                ("peek", "settings.open.inPeek", &list.peek),
                ("apps", "settings.open.inWindow", &list.apps),
            ] {
                rows.extend(choices.iter().enumerate().map(|(i, c)| OptionRow {
                    label: c.label.clone(),
                    value: format!("{kind}:{i}"),
                    hint: tr(group).into(),
                    selected: is_picked(o, key, Some(c)),
                    ..Default::default()
                }));
            }
        }
        Some(rows)
    }

    pub(crate) fn command_pick(&mut self, field: &str, value: &str, cx: &mut Context<Self>) {
        if let Some(key) = field.strip_prefix(CMD).and_then(row_key) {
            self.pick_open_with(&format!("{PICK}{key}"), value, cx);
        }
    }

    /// The count on the page's tab: none.
    pub fn count_open_with(&self) -> String {
        String::new()
    }

    /// One row: what it shows, the command that opens it, and where it opens.
    fn open_row(
        &self,
        state: &State,
        o: &Open,
        key: &'static str,
        label: &str,
        cx: &Context<Self>,
    ) -> AnyElement {
        let empty = Found::default();
        let list = state.found.get(key).unwrap_or(&empty);
        let name = div()
            .px(px(12.))
            .truncate()
            .font_weight(FontWeight::MEDIUM)
            .child(label.to_owned())
            .into_any_element();
        let field = format!("{CMD}{key}");
        let error = state
            .field_errors
            .iter()
            .find(|e| e.0 == key)
            .map(|e| e.2.clone());
        let command =
            self.editable_choice(&field, &shown(o, key), default_label(key), error, true, cx);
        let mode = self.cell_dim(if in_peek(o, list, key) {
            tr("settings.open.peek")
        } else {
            tr("settings.open.app")
        });
        let browse = self
            .set_btn(
                format!("browse:{key}"),
                tr("settings.open.chooseApp"),
                Btn::Std,
                Some(Self::press(cx, move |this, _, _, cx| {
                    this.choose_open_app(key, cx);
                })),
                cx,
            )
            .accessibility_label(format!("{} · {}", tr("settings.open.chooseApp"), label));
        let mode = div()
            .size_full()
            .flex()
            .items_center()
            .justify_between()
            .pr(px(12.))
            .child(mode)
            .child(browse)
            .into_any_element();
        self.set_row(&COLS, vec![name, command, mode])
            .into_any_element()
    }

    /// The page: its head, the column heads, then one row for each `[open]` key.
    pub fn page_open_with(&self, _window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut rows = vec![
            self.set_head(tr("settings.tab.open"), Vec::new(), cx),
            self.set_cols(&[
                (COLS[0], tr("settings.open.colShows")),
                (COLS[1], tr("settings.open.colWith")),
                (COLS[2], tr("settings.open.colOpensIn")),
            ]),
        ];
        let state = self.settings.as_ref().map(|s| &s.open_with);
        if let Some(state) = state
            && let Some(o) = &state.open
        {
            for (key, label) in ROWS {
                rows.push(self.open_row(state, o, key, tr(label), cx));
            }
        }
        if let Some(e) = state.and_then(|s| s.error.as_deref()) {
            rows.push(self.set_error(e));
        }
        rows
    }
}
