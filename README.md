<p align="center">
  <a href="https://github.com/solutionscay/skiff/releases/latest"><img src="https://img.shields.io/github/v/release/solutionscay/skiff?label=release" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/solutionscay/skiff" alt="MIT license"></a>
  <img src="https://img.shields.io/badge/platform-Linux%20%7C%20macOS-lightgrey" alt="Platforms: Linux and macOS">
</p>

<!-- hero: headline and tagline match the skiff-web home hero; the image is local; check with scripts/hero-sync.py -->
<h1 align="center">Give one order. The crew does the rest.</h1>

<p align="center">Run your coding agents together in one desktop window. Give the job to Admiral, the agent that divides the work and reports back to you.</p>

<p align="center">
  <a href="https://skiff.solutionscay.com/"><picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/readme/hero-evening.webp">
    <img src="docs/readme/hero-morning.webp" width="880" alt="Admiral and five colorful Skippers sail past a harbor town in a wooden boat.">
  </picture></a>
</p>
<!-- /hero -->

Skiff is a terminal app for coding agents, on Linux and macOS. You code with Claude Code,
Codex and other agents in its panes, many at once, across projects and Git worktrees.
Each pane shows what its agent needs: a bell when it asks for approval, a flag when it
finished a turn out of sight. Admiral records tasks and results in a ledger. Any agent
can do the same with the `skiff` command.

[Skiff](apps/gpui/README.md) (GPUI) is in active development. Skiff Classic
(Tauri) receives maintenance fixes only. You can keep both apps installed
side by side and switch between them. They share the same running sessions.

## Philosophy

Skiff manages sessions. The apps you already have do everything else. Skiff does not
edit files: it opens them in the editor, diff tool or file manager you set in
Settings › Open with.

Sessions outlive the window. `skiffd`, a daemon, owns every terminal. Close the window
and the agents keep running.

Skiff stays out of your agents' setup. It installs no hooks or plugins. It reads a
session's state from its screen and from the program in front of the terminal.
Each Host keeps its projects, agents and log settings in `projects.toml` in its Skiff
config folder. The app saves keyboard shortcuts, appearance and Open with
settings in `client.toml` in the local Skiff config folder.

## Install

Check which app the [latest release](https://github.com/solutionscay/skiff/releases/latest)
includes before you download a package.

- Linux (x86_64): `.deb`, `.rpm` or AppImage
- macOS (Apple Silicon): `.dmg`, signed and notarized

The `skiff` command ships with the app. It drives sessions from a shell or from an agent.
See the [CLI](https://github.com/solutionscay/skiff/wiki/CLI) page.

## Start

1. Add a project: a Git repository or a plain folder.
2. Make worktrees in it, and start agent or shell sessions in each one.
3. Put related sessions side by side in a named group.
4. Click the top row, Admiral, to start the Skiff agent. It hands tasks to your sessions
   and tracks them in a ledger.

<p align="center"><img src="docs/readme/app.webp" width="1600" alt="The Skiff window with made-up projects. The tree shows Admiral and the projects of the Bakery fleet, each with its Skipper and its sessions. A group of three panes is open. The free slots agent works on failing tests. The basket slots agent asks for permission to run a command, and its pane, its row in the tree and the Waiting count are amber. The rain round agent edits files."><br><sub>Work in one window: the tree, and three agents side by side. The one in amber waits for you.</sub></p>

Press F1 for every key. Press Ctrl+Shift+A (Cmd+Shift+A on macOS) for Mission control,
the whole agent hierarchy as a graph. The [wiki](https://github.com/solutionscay/skiff/wiki)
has the details: [Skiff agent](https://github.com/solutionscay/skiff/wiki/Skiff-agent),
[Open with](https://github.com/solutionscay/skiff/wiki/Open-with),
[skiffd](https://github.com/solutionscay/skiff/wiki/skiffd).

<p align="center"><img src="docs/readme/recorder.webp" width="1600" alt="The Recorder in Mission control with made-up projects: 12 minutes of work in five projects. Admiral, each Skipper and each agent have a lane on one timeline. Gray bars are finished tasks and hand-offs. Blue bars are tasks in progress. The amber bar is the basket slots task, which has waited 2 minutes for permission."><br><sub>See what happened: each session on a timeline, with its hand-offs, its tasks and its waits.</sub></p>

The website has the [user guide](https://skiff.solutionscay.com/guides/skiff-user-guide/) and
three guides on the work Skiff is for: [run coding agents in parallel](https://skiff.solutionscay.com/guides/run-coding-agents-in-parallel/),
[Git worktrees for coding agents](https://skiff.solutionscay.com/guides/git-worktrees-for-coding-agents/) and
[keep agent sessions running](https://skiff.solutionscay.com/guides/keep-agent-sessions-running/).

## Layout

```
crates/skiff-host-api Host contract types (no I/O)
crates/skiff-core    session model, wire protocol, projects.toml config, git, themes
crates/skiffd        daemon: owns every PTY, serves clients over a Unix socket
crates/skiff-host    Host data plane: projects, Git, files, images, ledger and Skipper over the Host API
crates/skiff-client  async client for the socket; Skiff agent setup shared by the app and the CLI
crates/skiff-cli     the `skiff` command: sessions, groups, the Skiff agent's ledger and watcher
apps/gpui            Skiff (GPUI)
apps/desktop         Skiff Classic (Tauri v2), vanilla TypeScript + xterm.js
  src-tauri          Rust side: config, git, open with, the skiffd connection, menus
  src/app            state, actions, keyboard, startup connections
  src/ui             DOM builders, dialogs, menus
  src/workspace      session tree, fleets, layouts, files, project actions
  src/terminal       xterm runtime, panes, search, clipboard, font size
  src/appearance     themes, colors, icons, settings
  src/i18n           UI words: t() and tn(), catalogs en.ts (source), es.ts and zh.ts
  src/platform       wire types, IPC bytes, file actions
  src/diagnostics    latency traces and memory counts
  src/styles         styles by owner, imported in cascade order
```

## Development

Every window has one selected Host. Sessions, projects, Git, files, images, ledger,
Skipper and agents come from that Host through the [Host API](docs/v2/Host-API.md).
**This Mac** is the local Host. Add an SSH Host in Settings › Hosts to work with a
server through the same surfaces. The app keeps only client-owned settings, window
state, known Hosts and local Open with applications.

```
cd apps/desktop && pnpm install && pnpm tauri dev
CARGO_BUILD_JOBS=8 cargo test -p CRATE TEST_NAME
cd apps/desktop && pnpm bundle   # packages for this OS, with skiffd, skiff and skiff-host inside
```

During a task, run only the tests for the code you changed. See
[AGENTS.md](AGENTS.md#testing). The [Glossary](https://github.com/solutionscay/skiff/wiki/Glossary)
names the parts of the screen and the session tree.

Test a daemon build on its own `SKIFF_SOCKET`. It gets its own state, and the running
daemon is not touched:

```
export SKIFF_SOCKET=/tmp/skiff-dev/skiffd.sock
cargo build -p skiffd -p skiff-cli
target/debug/skiffd &               # start the test daemon
target/debug/skiff daemon reload    # after a rebuild: move it to the new build
target/debug/skiff daemon stop      # end it and its sessions
```

Without `SKIFF_SOCKET`, `reload` and `stop` act on the running daemon.

When the daemon changes, raise the skiffd version in `crates/skiffd/Cargo.toml` and
`crates/skiff-core/Cargo.toml`. When the reload handover metadata changes, raise
`HANDOVER` in `crates/skiffd/src/session/reload.rs`. See
[skiffd › Development](https://github.com/solutionscay/skiff/wiki/skiffd#development).

To try a Host feature from your build (Settings › Usage, for example), run the dev
app on a private socket. `tauri dev` builds `skiffd`, `skiff` and `skiff-host` first,
and the app starts those builds on that socket, with their own state. The installed
`skiffd`, its `skiff-host` and your sessions keep running as they are:

```
cd apps/desktop && SKIFF_SOCKET=/tmp/skiff-dev/skiffd.sock pnpm tauri dev
```

Without `SKIFF_SOCKET`, the dev app connects to the running daemon and uses its
`skiff-host`, which may not have the new feature. The dev server takes port 1421. A
second dev app needs another port:
`--config '{"build":{"devUrl":"http://127.0.0.1:1431","beforeDevCommand":"cargo build -p skiffd -p skiff-cli -p skiff-host && pnpm dev --port 1431"}}'`.

Installed builds of Skiff and Skiff Classic share the daemon and settings.
Unpackaged GPUI builds use a private daemon by default. See
[apps/gpui/README.md](apps/gpui/README.md) for its build and launch steps.

CI builds separate drafts for `tauri-v*`, `gpui-v*` and `server-v*` tags.
See the [release guide](docs/release.md) for version selection and publication order.

## License

MIT
