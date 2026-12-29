# Skiff GPUI client

A native Rust client for Skiff. `skiffd` owns the PTYs. The client uses
`skiff-client` for sessions, groups, agents and events, and `skiff-core` for
projects and themes. Skiff's patched Alacritty and VTE crates decode the
terminal bytes. GPUI 0.3.0 draws the window, and [GPUI Kit](https://gpui-kit.com/)
1.2.0 supplies it together with the unstyled Base controls. The client has its
own Cargo workspace and lockfile.

## Build

Run these commands from the repository root. The client needs Rust 1.100 or
later: GPUI 0.3.0 does not compile with an older one. Linux needs the
[GPUI 0.3.0 build dependencies](https://docs.rs/crate/gpui/0.3.0) and a Vulkan
driver.

```sh
CARGO_BUILD_JOBS=8 cargo build --locked -p skiffd -p skiff-cli --target-dir target
CARGO_BUILD_JOBS=8 cargo build --locked --manifest-path apps/gpui/Cargo.toml --target-dir target
```

## Run with your agents

Start the client from a terminal or a launcher:

```sh
target/debug/skiff-gpui
```

The client uses its own daemon on a private socket:
`~/.local/state/skiff-gpui/skiffd.sock`. When that socket does not answer,
the client starts `target/debug/skiffd` there. The daemon:

- uses your HOME and the PATH of your login shell, so `claude`, `codex` and
  other agents find their programs and their own sign-in;
- keeps its state, `projects.toml` included, in
  `~/.local/state/skiff-gpui/skiffd.state/`;
- runs without the watcher;
- keeps running when you close the window. Open the client again to see the
  same sessions.

In this mode the client does not connect to the running Skiff daemon (see
[Live mode](#live-mode)) and does not change your Skiff files. It reads your `~/.config/skiff/projects.toml` for two things:

- the `[agents]` table, which it copies into its private `projects.toml` at
  each start, so custom and enabled agents are the same;
- your projects, which **Projects ›** + and Ctrl+Shift+O offer to add.
  **Choose folder…** opens the system folder picker.

To start an agent, select a project row and push its + (or Ctrl+Shift+T).
The menu lists Shell and each enabled agent with its command line. Digits
pick an entry. The session starts in the worktree of the row with the
configured command line. Nothing starts without a choice in the menu.

To stop the private daemon and end its sessions:

```sh
SKIFF_SOCKET=~/.local/state/skiff-gpui/skiffd.sock target/debug/skiff daemon stop
```

The daemon log is `~/.local/state/skiff-gpui/skiffd.log`.

## Live mode

```sh
target/debug/skiff-gpui --live
```

The client attaches to the default socket, the one the desktop app uses
(`$XDG_RUNTIME_DIR/skiff/skiffd.sock`). It drops any `SKIFF_SOCKET`,
`SKIFF_REAL_STATE`, `SKIFF_CONFIG`, `SKIFF_STATE` and `SKIFF_LEDGER` that it
inherits. When no daemon answers, it prints the socket and exits with
status 1. It starts no daemon or watcher. It saves text sizes in GPUI's
local state.

The window title is "Skiff live". The tree shows your projects from `projects.toml` (read only),
the daemon's groups and live sessions, the Admiral above Projects, each
project Skipper under its project and each fleet Skipper under its fleet
head. skiffd's `coordinator` and `skipper` marks identify them.

The desktop app and this client share the PTYs:

- It sends no resize. Output wraps at the pane width. A full-screen
  program keeps its grid. The pane follows the cursor at the chosen text size.
- It drops terminal query replies.
- It sends no seen mark. It does not create, end or rename sessions, and it
  does not save groups or start the Skiff agent. The + buttons, Projects ›,
  splits, empty pane tiles, Ctrl+Shift+T, O, D, S and W are off.

The focused pane takes keys and paste, at its current size, as a pane does
in the desktop app.

### Tree actions in live mode

Right-click a tree row or use the project or fleet menu button. You can
copy paths, show folders, open existing sessions and hide or show a fleet's
projects. The fleet visibility change lasts until the window closes.

To change the local daemon's sessions, groups, projects or worktrees, start
a window with tree writes enabled.

```sh
target/debug/skiff-gpui --live --allow-tree-writes
```

The title is “Skiff live (tree writes enabled)”. The choice applies to this
run only. Tree commands now use the shared daemon and project files.
Starting a Skipper can also start its watcher. End, Kill and Remove keep
their confirmation dialogs. The flag does not enable PTY resize, seen marks
or terminal replies.

## Test mode

With `SKIFF_SOCKET` set, the client attaches to that socket and starts
nothing. It refuses the default socket and `SKIFF_REAL_STATE=1`. Use a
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

The keys and the mouse follow the desktop app.

- The side panel has two views: Tree and Skippers. Ctrl+Alt+Shift+S
  switches them. The Skiff agent has the first row. A click or Enter on it
  starts the agent with `skiff skipper`, when it does not run.
- The tree and the terminal each hold the keys in turn. F6 steps between
  them. A clicked row keeps the keys: a project row opens and folds with
  Enter, Space, Left and Right. On a session row, a typed key goes to its
  terminal, and the terminal has the keys from then on.
- Ctrl+Shift+Up and Down step through every row of the tree. Ctrl+Shift+Left
  goes to the project row, Ctrl+Shift+Right back to the session, and
  Ctrl+Shift+Home to the main worktree. Ctrl+Shift+1 to 9 pick a project.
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
  a line. Ctrl+Shift+C copies and Ctrl+Shift+V pastes. Ctrl+C goes to the PTY.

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

Only Linux X11 was exercised. The Unix socket client limits platform
support. Check Wayland, macOS, font fallback, IME composition and non-US
keys separately. The renderer shapes each cell. It lacks terminal mouse
reporting, extended keyboard protocols and full cursor and text styles.

Skipper faces are drawn at rest: they do not blink or turn, and only the
plush finish is drawn. The client reads each face's `avatar.toml` and writes
none. In Settings, Usage reads no usage (that needs skiff-host), Hosts
shows this computer only, and Appearance has no Language row: the client
has English only. Glass draws its own ground picture under the app. The client
keeps the agent name lists and the avatar finish in its own state file.
Menus have no theme, file or Skipper items. There is no Mission control, Ledger, remote Host, shortcut
sheet, project menu, file tree, changes view, new worktree, pane drag,
`[keys]` override, zoom or localization. GPUI is pre-1.0. Keep the lockfile when building.
The archive dependency still needs an older `libc` for `ENOATTR`.
