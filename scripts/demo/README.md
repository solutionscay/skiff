# Simulated demo

A scripted run of Skiff for a screen recording, with no real agents. Three
Hosts each get one command. Each Admiral hands off to two project Skippers,
the Skippers start 14 workers in all, one worker stops at an approval prompt
for you to answer, and the results come back up to each Admiral.

Everything runs on private sockets and state under `/tmp/skiff-demo-$UID`.
Your own skiffd, `~/.config/skiff`, `~/skiff-agent` and your Hosts list are
not touched.

## What it runs

- **Three Hosts**: `nimbus`, `granite` and `lantern`. Each is its own
  `skiffd` and `skiff-host` with its own state. The dev app reaches them over
  ssh, as it reaches any server: a private `sshd` runs as you on
  `127.0.0.1` ports 2231, 2232 and 2233. Its login for each port points
  `XDG_RUNTIME_DIR` at that Host's folder, so the app finds that Host's
  socket.
- **The app** is the dev app (`pnpm tauri dev`, port 1451) on its own
  private socket and config. It opens with the three Hosts connected, one
  block each in Mission control. This computer is not connected.
- **Agents** are `scripts/demo/bin/claude`, a fake that draws a Claude-like
  screen and plays `scenario.py`. The ledger rows are real: the fakes run
  `skiff ledger add`, `handoff`, `update` and `report` in their panes.
  Workers show diffs, new files and test runs. A Skipper stays in its turn
  on `skiff wait` until its workers end. The transcript shows the demo's
  folders as a real Host has them: `~/skiff-agent/...` and `~/src/...`.
- **Themes**: the projects have no theme of their own. Every screen takes
  the app theme, so all shots share one look.

On macOS the demo needs a python that is not a framework build for the
fake agents: the system `python3` runs as `Python`, which skiffd does not
take for an agent. The demo uses `uv python find`, or `SKIFF_DEMO_PYTHON`.

One-time setup, done by the first run:

- The demo's ssh host key goes into `~/.ssh/known_hosts` for
  `[127.0.0.1]:2231-2233`, marked `skiff-demo`. The key itself is kept in
  `~/.local/state/skiff-demo/`. `run.sh --forget` removes both.
- The private sshd accepts the public keys from your ssh agent and
  `~/.ssh/*.pub`. The app logs in with them, so one of them must work without
  a passphrase prompt (an unlocked agent key does).
- `pnpm install` in `apps/desktop`, as for any dev run.

## Start

Run `scripts/demo/run.sh` from the repository. It builds, starts the three
Hosts and the dev app, and waits until the app has logged in to each Host.
The first run also builds the app, which takes some minutes. Then the
terminal asks for Enter: nothing has been sent yet.

## Shot list

Mission control opens on the Recorder, the fan-out plays there, then Crew
and Recorder take turns while the work runs. Times are from the first
command going out, at `--speed 1`.

| Time | On screen | What you do |
|---|---|---|
| before | The terminal says `the app reaches nimbus, granite and lantern` and asks for Enter. | Open Mission control (Ctrl+Shift+A) and pick **Recorder**. Press `=` about 11 times, until the window label at the bottom left reads `· 5m`: the default hour squeezes the run into the right edge. The length is kept, so a second take needs no zoom. Start the GNOME recorder (Ctrl+Shift+Alt+R), then press Enter in the terminal. |
| 0:03 | nimbus: the Admiral's lane turns blue. | Stay on the Recorder. |
| 0:15 | nimbus: send ticks drop from the Admiral to the ledger-api and billing-web Skippers, and their hand-off brackets open. | |
| 0:20 | granite: the Admiral gets its command. | |
| 0:28 | nimbus: five worker rows appear and start, each with its task bracket. | |
| 0:33 – 0:45 | granite: Skippers start, then their workers. | |
| 0:38 – 1:05 | lantern: command, Skippers, workers. All three Hosts are now fanned out. | |
| 1:05 | Every worker is busy. | Switch to **Crew**: the three Host trees, Admiral, Skippers and workers. |
| 1:15 | nimbus workers finish; result chips show. | Back to **Recorder**. |
| 1:20 – 1:45 | nimbus Skippers report their hand-offs, then the nimbus Admiral reports: `reported` on its brackets. | Optional: Crew and back. |
| 1:28 | granite: `migration 0042` stops at "Do you want to proceed?". The header shows **Waiting 1** in amber, and its row turns amber. The terminal says so. | Click the amber `migration 0042` row and press Enter: its pane opens. Press Enter (1. Yes). Then Ctrl+Shift+A and Recorder again. |
| +0:10 | The migration runs; the wait stays on its row as an amber span. | Crew, then Recorder. |
| ~1:55 | lantern's Skippers and Admiral report. | |
| ~2:05 | granite's Skippers and Admiral report. The terminal says `scenario finished` and prints each Host's ledger. | Last Crew / Recorder toggle, then stop the recording. |

The later times move by as long as you take to approve. `--speed 0.8`
stretches the run, `--speed 1.5` shortens it.

## Stop

Press Ctrl+C in the terminal. It stops the app, the three daemons and their
skiff-host, the sshd, the fake agents and the watchers, and removes
`/tmp/skiff-demo-$UID`. Ctrl+C and SIGTERM both do it in a bounded time:
SIGTERM to every demo process, at most 3 s of wait, SIGKILL for the rest.
The demo's processes are those with its socket in their environment, and
its own sshd.

## Options

| Flag | Effect |
|---|---|
| `--speed N` | Plays N times as fast: `--speed 2` halves the run, `--speed 0.7` slows it. |
| `--go` | Starts on its own, `--lead-in` seconds (default 5) after the app reaches the Hosts, not on Enter. |
| `--auto-approve SECS` | Answers the approval prompt after SECS. For a rehearsal with no person. |
| `--headless` | No app, no sshd: the Hosts and the scenario only. |
| `--exit-when-done` | Cleans up and exits when the scenario ends. |
| `--work N` | A worker's steps take N times longer. The rest of the run keeps its pace. `--work 14` gives a run of about 16 minutes. |
| `--starts HOST=SECS,...` | When each Host's command goes out, in seconds from the start. Default `nimbus=3,granite=20,lantern=38`. `granite=0,lantern=8,nimbus=12` keeps every Host at work when `migration 0042` stops for approval: the moment for a still. |
| `--keep` | Keeps `/tmp/skiff-demo-$UID` after exit, to inspect ledgers and logs. |
| `--no-build` | Skips `cargo build`. |
| `--forget` | Removes the demo host key from `~/.ssh/known_hosts` and exits. |

A rehearsal with no app: `scripts/demo/run.sh --headless --go --auto-approve 5 --exit-when-done`.

## Product shots

The README and website images come from one long run:

```sh
scripts/demo/run.sh --go --lead-in 240 --work 14 \
  --starts granite=0,nimbus=25,lantern=50 --auto-approve 150
```

- Before the first command: pick granite's Admiral in the tree. Its pane
  shows the plan and the hand-offs, and the Tasks panel fills in.
- About 8 minutes in, `migration 0042` stops for approval while all other
  workers still work. Crew at 78%, with the lit card's panel open on
  `migration 0042`, shows the prompt. The main window on a worker shows its
  diffs and test runs.
- After the run (about 16 minutes): the Recorder, zoomed to the run.
