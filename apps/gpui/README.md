# Skiff (GPUI)

A native Rust client for Skiff. `skiffd` owns the PTYs. The client uses
`skiff-client` for sessions, groups, agents and events, and `skiff-core` for
projects and themes. Skiff's patched Alacritty and VTE crates decode the
terminal bytes. GPUI 0.3.0 draws the window, and [GPUI Kit](https://gpui-kit.com/)
1.2.0 supplies it together with the unstyled Base controls. The client has its
own Cargo workspace and lockfile.

## Build

Run both commands from the repository root with Rust 1.100 or later.
The debug build at `7477205e` used Rust 1.101.0. Keep both checked-in
lockfiles. Linux needs the
[GPUI 0.3.0 build dependencies](https://docs.rs/crate/gpui/0.3.0) and a Vulkan
driver.

```sh
CARGO_BUILD_JOBS=8 cargo build --locked -p skiffd -p skiff-host -p skiff-cli --target-dir target
CARGO_BUILD_JOBS=8 cargo build --locked --manifest-path apps/gpui/Cargo.toml --target-dir target
```

Keep the binaries together in `target/debug`. In all modes, after
`skiffd` answers, the client connects to the local `skiff-host` or starts
it for Host status and Usage. The CLI binary is `skiff`. A debug build of
`skiff-gpui` builds `skiff` from the same checkout and puts it beside
`skiff-gpui`, as the packages do. Release builds do not.

## Installed packages

The Linux packages and macOS app share the default Skiff daemon, sessions
and settings with Tauri. If no daemon listens, GPUI starts the bundled
`skiffd` on the default socket. If startup fails, GPUI exits with an error.
Closing the window leaves the daemon running.

[Live mode](#live-mode) uses the same settings but only attaches.
An explicit [test socket](#test-mode) takes precedence over the package
default. These rules also apply when you run the packaged binary directly.

## Run an unpackaged build

Start the client from a terminal or a launcher:

```sh
target/debug/skiff-gpui
```

Without `SKIFF_SOCKET` or `--live`, unpackaged debug and release builds use a private daemon.
The default Linux socket is
`~/.local/state/skiff-gpui/skiffd.sock`. When that socket does not answer,
the client starts `target/debug/skiffd` there. The daemon:

- uses your HOME and the PATH of your login shell, so `claude`, `codex` and
  other agents find their programs and their own sign-in;
- keeps its state, `projects.toml` included, in
  `~/.local/state/skiff-gpui/skiffd.state/`;
- runs without the watcher;
- keeps running when you close the window. Open the client again to see the
  same sessions.

Private mode keeps sessions separate from [live mode](#live-mode).
It reads your `~/.config/skiff/projects.toml` for two things:

- the `[agents]` table, which it copies into its private `projects.toml` at
  each start, so custom and enabled agents are the same;
- your projects, which **Projects ›** + and Ctrl+Shift+O offer to add.
  **Choose folder…** opens the system folder picker. With no project left
  to offer, + and Ctrl+Shift+O open the picker at once.

To start an agent, select a project row and push its + (or Ctrl+Shift+T).
The menu lists the project's Skipper, Shell, each enabled agent and New
group. Digits pick an entry. The session starts in the worktree of the row with the
configured command line. Nothing starts without a choice in the menu.

To stop the private daemon and end its sessions:

```sh
SKIFF_SOCKET=~/.local/state/skiff-gpui/skiffd.sock target/debug/skiff daemon stop
```

The daemon log is `~/.local/state/skiff-gpui/skiffd.log`.

After a daemon restart, saved sessions return as shells. When the pane
header offers Resume, use it to choose how to resume the former agent.
Closing and reopening the window alone reconnects to the running sessions.

## Live mode

```sh
target/debug/skiff-gpui --live
```

With `--live`, the client connects to the running desktop daemon at
`$XDG_RUNTIME_DIR/skiff/skiffd.sock` on Linux. If the socket does not
answer, the client prints the path and exits with status 1. It ignores
inherited `SKIFF_SOCKET`, `SKIFF_REAL_STATE`, `SKIFF_CONFIG`, `SKIFF_STATE`
and `SKIFF_LEDGER`. It cannot start or restart the live `skiffd`.
It starts no watcher and makes no private copy of your projects.

**Changes in this window affect your running Skiff sessions and settings.**
Use the tree, menus and keyboard to manage projects, groups, sessions and
Skippers. Settings uses your Skiff files, including `client.toml` for the
app theme, Glass and app text size. Files and the Ledger use the same
local data as the desktop app. Host actions stay on the selected Host.

The front window sizes each visible terminal, answers terminal queries and
marks output seen in the focused pane. A background GPUI window follows
the shared terminal size. Closing the window leaves sessions running.
Reopen it to reconnect. End session and Kill all sessions ask first.

## Test mode

With `SKIFF_SOCKET` set and no `--live`, the client attaches to an existing
private `skiffd`. It can still start `skiff-host`. It refuses the default
socket and `SKIFF_REAL_STATE=1`. Use a
temporary HOME and XDG folders, and stand-in agent programs on PATH. A
temporary home does not sandbox commands.

On Linux, run the test on a private X11 display such as Xvfb with a Vulkan
software driver (Mesa Lavapipe), so it does not use your clipboard. Xvfb
paints the window after the first pointer or key event.

A daemon refuses to start inside a Skiff pane's `skiff-sessions.slice`
unless it can move itself out through the user bus. In a test with a
temporary `XDG_RUNTIME_DIR`, start the run from its own scope:
`systemd-run --user --scope --collect -- …`.

## Controls

These are the Linux defaults. F1 shows the current bindings.

- The side panel has two views: Tree and Skippers. Ctrl+Alt+Shift+S
  switches them. The Skiff agent has the first row. A click or Enter on it
  starts the agent when it does not run.
- The list, the panes and the Ledger each hold the keys in turn. F6 and
  Shift+F6 cycle them. A clicked row keeps the keys: a project row opens and folds with
  Enter, Space, Left and Right. On a session row, a typed key goes to its
  terminal, and the terminal has the keys from then on.
- Ctrl+Shift+Up and Down step through every row of the tree. Ctrl+Shift+Left
  and Right move one region: list, panes, Ledger. They stop at each edge.
  Left from the panes goes to the project row, and from a session row in the
  list to its project row. Ctrl+Shift+Home goes to the main worktree.
  Ctrl+Shift+1 to 9 pick a project.
- The + on a project or worktree row opens the start menu. Ctrl+Shift+T
  opens it for the selected row, else for the focused session's worktree.
- Ctrl+Shift+O adds a project. Ctrl+Shift+J goes to the next waiting session.
- Ctrl+Shift+D adds a pane on the right and Ctrl+Shift+S adds one below:
  a list asks what to start there. The split saves a group. Click a group row to
  show its layout. Drag a divider to resize a split.
- An empty pane of a group shows Shell and each enabled agent as tiles. A
  click or a digit starts one there. The arrows move over the tiles, Tab goes
  to the next empty pane, and Delete drops the pane.
- The pane head has the desktop app's buttons, on the focused pane and on a
  hovered head: Maximize pane (Ctrl+Shift+Enter) in a split, Focus mode
  (Ctrl+Shift+E), and × on a group's pane (Ctrl+Shift+W), which takes the
  session out of the group. A double-click on a head zooms the pane.
- A right-click on a session row, a pane or a group opens its menu. A key
  that an item shows picks that item while the menu is open.
- F2, Ctrl+Shift+R or a double-click renames a session or a group in its
  row. Ctrl+Shift+K ends the highlighted session, or every session of a
  highlighted group. It asks first.
- Ctrl+Shift+P, or the search cell of the top bar, opens the command
  palette: commands, sessions and worktrees.
- The menus are in a menu bar or behind the menu button of the top bar, as
  Settings › Appearance › Menu says. F1 shows the keys. Ctrl+Shift+M, the
  Menu key and Shift+F10 open the menu of the highlighted row.
- A right-click on a project's row or a worktree's row opens its menu:
  new session, New worktree…, the folder, the path, color, theme and
  initials, Close project, Remove project… and Remove worktree…. A menu
  item with more choices opens them beside it. Ctrl+Shift+N asks for a new
  worktree, Ctrl+Shift+Z opens the project's folder, Ctrl+Shift+Y copies its
  path and Ctrl+Shift+I sets its color. File › Open closed project opens a
  closed project again.
- A worktree with changed files has a Changes row. It opens to the files,
  each with its status letter and its line counts. Ctrl+Shift+G, or Sidebar ›
  Changes in the project menu, shows or hides them for the project.
- Ctrl+Shift+H, or Sidebar › Files in the project menu, shows a Files row
  under each worktree: its folders and files. A worktree's row folds, and
  a folded one shows its line counts.
- The current row of Changes or Files shows its preview over the panes: a
  card for a folder, the diff for a changed file, and the Open with tool
  for a file. Enter goes into the preview, Shift+Enter opens the file
  itself, and Esc closes the preview.
- An editor that the preview runs keeps running when you leave its row,
  and the row shows it again with what it holds. A drag selects text in
  the preview and Ctrl+Shift+C copies it.
- New group in the project and worktree menus makes a group of empty panes
  in one of six layouts. Appearance › Icon picks the project's icon,
  detects one, or keeps the letters.
- The project menu starts, opens and stops the project's Skipper, puts the
  project in a fleet, and sets a background image and how opaque the panes
  are over it. A fleet's head folds, and its menu starts the fleet's
  Skipper, hides or shows its projects, renames the fleet or removes it.
- An editor of the preview that still runs when the client quits shows
  again on its file's row in the next run.
- File › New workspace…, Open workspace… and Open recent workspace show
  some projects and fleets in the tree, from a `.skiffw` file the desktop
  app reads too. In a workspace, the project and fleet menus and the + over
  Projects add to it and remove from it. Show all projects closes it.
  A change to the file from elsewhere shows within 2 seconds, and a change
  here never replaces it. Folds and the picked project are saved in it.
- Drag a project's row to move it, to put it in a fleet, to take it out, or
  onto a lone project to make a fleet. Drag a fleet's head to move the
  fleet whole. Esc cancels a drag. A new fleet gets a name field under
  its head.
- The `[keys]` table of `client.toml` sets an action's key, with the
  desktop app's action names: `palette = "ctrl+alt+p"`. The menus and the
  F1 sheet show the keys that are set.
- Ctrl+Shift+B goes back to the last session and Ctrl+Shift+L shows or
  starts the Skiff agent.
- Ctrl+Shift+A opens or closes Mission control. Crew shows Skippers and
  their agents. Recorder shows activity over time. Ctrl+Shift+P searches
  the open board.
- Ctrl+Shift+F opens Find in the terminal. Ctrl+Shift+period opens Usage.
- View › Bigger text (Ctrl+Shift+= or Ctrl+Shift++), Smaller text
  (Ctrl+Shift+-) and Reset text size (Ctrl+Shift+0) act on the terminal
  or session row with the keys. Reset returns that pane to the app size.
  On other rows, or with Alt, these keys change the app size. Each pane
  keeps its offset. The default is 13 px. The range is 8 to 28 px.
- Ctrl+Shift+comma, or the gear, opens Settings with the desktop app's
  eleven pages. Ctrl+Shift+Up and Down step the pages, and Esc closes it.
  A text field has a caret, a selection by keys and mouse, and cut, copy
  and paste. Tab goes to the next field.
- Click a pane or use Ctrl+Alt+Shift+Arrow to focus it.
- Scroll with the wheel. Drag to select, double-click a word or triple-click
  a line. When a program requests mouse reports, hold Shift for local
  selection or scrolling. Ctrl+Shift+C copies and Ctrl+Shift+V pastes.
  Ctrl+C goes to the PTY.

## What it shows

The daemon reports each session's state, title, foreground program, exit,
unread result and program status (OSC 7501). The client applies these
events as they come, for sessions that the client, the CLI or a shell
started. It reads no agent's screen. The tree has projects, fleets,
worktrees, groups and sessions. Agent glyphs follow the foreground program,
so an agent typed in a shell shows its glyph, and the shell glyph returns
when it exits. Colors come from the app theme in your `client.toml`, and
each project's terminals use the project theme.

## Limits

**Hosts and settings.** Mission control can show several Hosts. Earlier
comparisons used simulated remote Hosts. A remote Ledger shows Tasks
only. Tauri also shows Schedules. When you select a remote Host, its
Host settings pages are unavailable. App settings stay local.
GPUI keeps pane text offsets, agent name lists, the avatar finish and
remote Skipper avatars in its own state file, `skiff-gpui/local.toml`.

**Language.** GPUI reads the desktop catalogs for English, Spanish and
Simplified Chinese. Restart the client after changing the language in
Settings › Appearance. Missing translations fall back to English.
Startup errors and messages from other programs can remain in English.

**Terminal.** GPUI handles xterm mouse tracking, including SGR cell and
pixel reports. It draws block, beam and underline cursors. The renderer
shapes text per cell and draws different underline styles as a single
line. Extended keyboard protocols remain a gap.

**Display and input.** Earlier Linux checks covered X11 and nested
Wayland. At 1× and 2× on Wayland, pointer positions matched the grid.
A synthetic input method exercised composition in a session. On a German
layout, pressing the dead acute key then Esc sent the accent before Esc.
Recheck this case and composition in both the session and the peek.
Full IME candidate selection, other layouts, fractional scaling, font
fallback, physical GPU output and macOS remain unverified.

**Interaction.** Earlier builds showed focus loss after canceling Close
project and clipped Spanish text in Settings › Files at 760 px. Recheck
both with the current layout and Kit controls. The Linux menus, dialog
focus, overlay scrollbars, session drags, file drops and clipboard format
selection still need checks against the Tauri client. The extra X11
clipboard reader skips incremental transfers.
