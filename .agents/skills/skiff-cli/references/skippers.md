# Project and fleet Skippers

A project or a fleet can have one Skipper. It starts only when a person or a hand-off starts it. While a fleet Skipper runs, the projects of its fleet have no Skipper of their own.

## Hand work over

`skiff ledger handoff SCOPE "TASK" --title "..." [--parent UID]`. Only Admiral hands off.

- SCOPE is a name from `skiff projects --json`. For a name that is both a project and a fleet, use `project:NAME` or `fleet:NAME`.
- The hand-off row is Admiral's. The tasks under it belong to that Skipper: read them, do not change them. Their `[watch]` bullets go to that Skipper.
- For a follow-up, give `--parent UID` of the earlier hand-off, or name its uid.
- Give the person's words and the decisions in force. Leave out what earlier rows did: `brief.md`, which Skiff writes, gives their state.
- `ledger report` on the hand-off also reports the done tasks under it.
- A refusal names what to do: hand off to the fleet, or to one project. Only the person starts a fleet Skipper over running project Skippers.

## When a Skipper stops

Do not start it yourself. When the person or your next hand-off starts it, its open hand-offs go back to `pending`: send each with `skiff ledger send UID --enter`.

## Take a Skipper over

Do this only when the person asks. Do not `skiff kill` the Skipper.

1. Run `skiff skipper takeover --project P`, or `--fleet F`. It moves every row of that Skipper to Admiral and closes the open hand-offs to it. The Skipper ends when idle.
2. Read the output: the open rows, their panes and the Skipper's last screen lines.
3. Report the done tasks to the person. Follow the open ones as your own.

## Files and sessions

- Admiral's folder is `~/skiff-agent` by default. A project Skipper's files are in `projects/<project>/` there, and a fleet Skipper's in `fleets/<fleet>/`: `SKIPPER.md` and `results/`.
- A project or fleet Skipper's session is named `<project> Skipper` or `<fleet> Skipper`.
- `skiff skipper --no-attach` prints the id of Admiral's session. `--project P` and `--fleet F` find or start a Skipper.

## Instruction files

`AGENTS.md` and each `SKIPPER.md` start as a template. Skiff updates a file that nobody edited. It never overwrites an edited one.

- `skiff skipper template ls` lists the files and their status.
- `skiff skipper template diff SCOPE` shows the change. `-` lines are the file, `+` lines the template.
- `skiff skipper template apply SCOPE` replaces the file. The old file goes to `<name>.bak`. Run it only when the person asks.
