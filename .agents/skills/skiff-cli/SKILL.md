---
name: skiff-cli
description: Manage Skiff sessions and coordinate agent tasks with the skiff CLI. Use to list or report sessions, start agents, arrange panes, send tasks, monitor work, collect results, or stop requested sessions. Works from Skiff panes and external shells such as Termius.
---

# Skiff CLI

`skiff` talks to `skiffd`, the daemon that owns every Skiff terminal. The app and the CLI see the same sessions and groups.

`skiff COMMAND --help` gives the full flags, exit codes and JSON fields. Read it before you use a command in a way that this file does not show.

`skiff skill path` prints the path of this file. Use it after a compaction, or in an agent that has no skills system.

The `references/` folder next to this file has the details. Do not read it at start. Open one file, only for its case:

| File | When |
|---|---|
| `references/ledger.md` | A ledger state, a close or a `[watch]` bullet is not clear, or the person asks to clean up the ledger. |
| `references/send-back.md` | The result of a ledger task is not correct. |
| `references/skippers.md` | You hand work to a project or fleet Skipper, take one over, or an instruction file has a template warning. |

## Boot sequence

Do these steps once per task, before the first other command. A Skipper does the First steps of its instructions in their place.

1. Run `skiff status`. If the command is not found, stop. Tell the user to run Help › Install skiff command… in Skiff. If skiffd does not run, stop and tell the user to open Skiff. If it prints a warning, tell the user.
2. Check `$SKIFF_SESSION`. If it is set, you run in a Skiff pane. Then `.` is your own session, and `--group .` is the group of your pane. If it is not set, use ids.
3. Run `skiff ls --json` and `skiff group ls --json`. Read the JSON, not the tables. `"coordinator": true` marks the Skiff agent's session.

## Names

- A session is a full id, a unique id prefix, or the name the sidebar shows. A group is an id, a prefix or a name.
- Names change and can repeat. Use ids in scripts.
- Name a session for one issue `#N feature`: `#136 kanban and calendar`. Name any other session with 2 to 4 words that say the task, without the project name. Name a group after the work it holds.

## Commands

| Task | Command |
|---|---|
| List sessions, groups, projects | `skiff ls --json`, `skiff g ls --json`, `skiff projects --json` |
| Show the user what is open | `python3 <skill folder>/scripts/session_report.py --width 100` (`--mobile` for a phone or a mobile chat; needs Rich) |
| Add, remove a project | `skiff projects add PATH [--fleet F]`, `skiff projects remove NAME` |
| Start an agent | `skiff new --agent ID --name N [--model M] [--cwd DIR]` |
| Start a task type | `skiff new --type T --name N [--model M] [--cwd DIR]` |
| Start a shell, a command | `skiff new --name N`, `skiff new -- npm run dev` |
| Start next to me, in a group | `skiff new --agent codex --name N --group .` |
| Type into an idle agent | `skiff send S "text" --enter` |
| Type a command into an idle shell | `skiff send S "make test" --enter --shell` |
| Send a long prompt | `skiff send S - --enter < prompt.md` |
| Read the screen | `skiff peek S [-n 40]` |
| Wait for a turn's end, for a stop | `skiff wait S --for turn`, `skiff wait S --for idle` |
| Wait for the first of several | `skiff wait S1 S2 --any --for idle` |
| Wait in the background | `skiff events --json S --until turn,exit,blocked,waiting [--timeout SECS]` |
| Rename, mark seen | `skiff rename S "name"`, `skiff seen S` |
| Stop a working turn, keep the session | `skiff interrupt S` |
| Stop sessions | `skiff kill S...` |
| Groups | `skiff g new --name N [--cwd DIR] [S...]`, `g add G S [--split right\|down\|left\|up]`, `g rm G S`, `g rename G N`, `g delete G...` |
| Themes, Open with | `skiff theme --help`, `skiff open-with --help` |
| Ledger, schedules | `skiff ledger --help`, `skiff schedule --help` |

- `skiff new` prints the new id.
- `--cwd` is relative to your current folder. With `--group` and no `--cwd`, the session starts in the group's folder.
- A group holds 4 panes at most. A session is in one group at most: `g add` takes it out of its old group.

States: `working`, `waiting`, `idle`, `done`.

- `waiting` is an approval prompt or a bell. Only a person answers it.
- `idle` means no output for a while. It does not prove that the agent is done.
- An agent that exits leaves a shell in its pane. `done` means the shell exited too.

## Task types

`skiff agents --json` prints the agents and the person's task types.

1. Pick the type yourself. Do not use a row whose `error` is not null.
2. If a task fits a type, start it with `--type T`. If not, start the project's agent with `--agent`.
3. If the person names a model, add `--model M`.

A type can have an instruction `file`. The agent gets it at start. Do not repeat it in the task text. Do not write the file: the person owns it.

## Send a task

1. Find the pane in the JSON. Use its id. Confirm its working directory. A new agent must boot first: `skiff wait S --for idle`.
2. Run `skiff peek S -n 40`. Check the current result and the input box. If the task already runs or is complete, report that. Do not send it again. An empty input box can show a prompt suggestion that the person did not type: `peek` hides a dim one (Claude Code) and prints a colored one (Antigravity) as text.
3. Write a clear task: the result, the scope, the context, the permitted actions, and what to report. An investigation request permits an investigation only. Pass on a permission to fix or deploy only when the user gave it.
4. For several agents, give each a different task and folder. If they share a repository, say which files each one can change.

A send with `--enter` to a busy agent joins the session's message queue: it prints `queued: N in line` and exits 0. skiffd sends the first message when a turn of that agent ends with done, one message for each turn. The message is not delivered yet: `skiff queue S` shows the line and why it waits, and `skiff wait S --for queue` returns when it is empty. Do not send the same text again.

- The line waits after an error or a stopped turn, at a prompt, and while the person has a draft. Only `skiff queue next S` or the next turn that ends with done moves it. Report a line that waits. Do not run `queue next` unless the user asked.
- `skiff queue rm S N` removes one message and `skiff queue clear S` removes all. Remove only messages that you added.
- `--no-queue` gives exit 4 for a busy session, as before. `--interrupt` stops the open turn and sends now: use it only when the user asked to interrupt.
- The queue needs an agent that reports its state to Skiff. In every other case a busy session gets exit 4.

A refused send types nothing. Do not wait and retry. Do not interrupt the pane to make room. Report that the task was not delivered.

| Exit | Condition | What to do |
|---|---|---|
| 0 | Sent and confirmed | |
| 1 | Error, for example no match or more than one | Read the message. |
| 3 | The session is `waiting` | Tell the user the pane's name and id. End the turn. Do not retry until the user says so. |
| 4, 9 | A turn is open and the message cannot join the queue, or the session took input after the check | Do not wait and do not retry. |
| 12 | With `--interrupt`: the turn did not stop. Nothing was sent. | Report it. |
| 5 | A shell or an unknown program is in front | Add `--shell` only to type a shell command, or for a `skiff new -- CMD` session or a custom agent. |
| 6 | The session is `done` | Start a new session. |
| 7 | The session is your own | Send to another session. |
| 11 | Not confirmed: paste. The text did not show. Enter was not pressed. | Report it at once: the pane (name and id) and the failed step. Do not end your turn silently. |
| 8 | Not confirmed: enter. No turn started. The text can be in the input box. | As for 11. |
| 12 | `interrupt` or `--replace`: the turn did not stop, or it left text in the input box | As for 11. |

After exit 11, 8 or 12 the pane shows "needs you". Do not send again until the user has handled the pane.

## Collect the result

Keep monitoring after a send when the user wants the result. A request only to deliver a message ends when the send exits 0.

- For one pane, use `skiff wait S --for turn`. It returns at once for a turn that ended and is unread. From an agent it stops after 45 seconds, 60 at most. On a timeout (exit 1), peek and wait again while the task runs.
- Finish one wait before you start another. To keep your turn free, run `skiff events` with `--until` as a background job. It sees only what happens after it starts. Do not cut its output with `grep -m1` or `head`.
- `wait` exits 2 when a session closed first, 3 when one is `waiting`, and 4 when a turn ended in an error.
- After each wait and each event, run `peek`. An empty prompt or a bare `idle` proves neither work nor completion. Read the result on the screen.
- Do not report a task as done from the state alone. Collect the result, the checks and any blocker.
- For a deployment, get the agent's deployment result before you call it live. Keep local checks apart from production checks.
- A child leaves its result on screen. For a long result, give the child a file path.

## The Skiff agent and its ledger

The Skiff agent is the main Skipper and the normal coordinator. Its default name is Admiral. A project or a fleet can have its own Skipper. Each one runs in its own session and records its tasks in one ledger, with `skiff ledger`. `ledger ls`, `show` and `stale` work from anywhere. Only a coordinator or the person changes a row, and a coordinator changes only its own.

`skiff watch` types `[watch]` messages into a Skipper's pane when its tasks need it. `skiff inbox` prints the same notices. The Skipper's instruction files say how to use both.

## Rules

- Never signal skiffd (`kill`, `pkill`, `killall`).
- Do these only when the user asks:
  - `skiff daemon stop` (it ends every session) and `skiff daemon reload`;
  - `skiff kill --force`, `skiff unblock`, `skiff projects remove --end-sessions`;
  - `skiff ledger close`, `prune` and each `--flush`;
  - `skiff skipper takeover` and `skiff skipper template apply`;
  - a change of a theme or of an Open with command.
- Never open or edit `ledger.db`. Never pass `--person`: it is for a person in a shell outside Skiff.
- Do not `kill` a session, or take it out of its group, unless the user named it or you started it in this task. `kill` exits 10 for a session with an open ledger task: close the task first.
- Do not `send` to a session you did not start unless the user asked. A request in this conversation counts. A standing permission in the instructions file of your own folder also counts, such as the Skiff agent's `AGENTS.md`.
- A standing permission covers `send` only. It does not cover `kill`, removal from a group, approvals or theme changes. Every `send` and `wait` refusal still applies.
- Only a person answers an approval. Do not answer the prompt.
- Start agents only in the requested scope.
- Never wait for the session that started you. A send to a busy parent joins its queue, or gets exit 4. In both cases leave the result on screen or in a file and end your turn.
- If a child's report names another pane that needs a person, pass the report to the user and stop.
