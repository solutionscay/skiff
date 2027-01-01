# Ledger details

`skiff ledger --help` and `skiff ledger COMMAND --help` give every flag, state and exit code. This file has what they do not say.

## States

- `blocked` means the pane needs the person: the app shows "needs you". Use `--replace` only to replace the work in that pane. It can interrupt the old turn before it sends the new task. On exit 12, nothing was sent. If the turn did not stop, the old task keeps its state. If it stopped with text in the input box, the task closes as interrupted. Read the pane. With `add --send`, the new row can stay pending.
- `interrupted`: the pane restarted after the send. It is a new shell under the old id, so the task does not run. Send it again only when the person says so.
- `gone`: the session closed. Skiff set the task `done`, outcome `unobserved`. Tell the person, then report it. To run it again: `skiff ledger update UID --pane S --state pending`, then `skiff ledger send UID --enter`.
- `elsewhere`: the task is on another daemon. It is not gone. Do not reassign or close it.
- With `add --expect result` or `--expect commit`, `update --state done` checks that evidence. If it is missing, the outcome is `unobserved`.

## Work and closing

Work is a plan with its tasks, or a task with no plan. Done is not closed.

- Skiff closes work by itself when every task in it is closed: reported, flushed by the person, or its session closed. An idle session is not closed. A plan with no task stays open.
- `ledger close` is for work that the person says is over before each task is reported.
- `ledger reopen` is for closed work that the person says is not over, or for work that waits on the person.
- `ledger stale` lists what stays open, and why. The person can close an idle session to close its task.
- `ledger prune` removes closed work from the ledger and keeps the files. Run it only when the person asks. Use `--yes` to apply the preview.
- Add `--flush` to `ledger close`, `ledger prune --yes` or `ledger rm` only when the person asks. It removes the rows, flushes eligible work folders and ends the task panes on their own Hosts. Unsaved input and running jobs are lost. Admiral, Skippers and panes with other open or unflushed tasks stay. The output lists each pane ended or kept. Use `--json` for the same details.

## Plans

- A follow-up joins its work with `--parent UID`: the plan, or any task in it. A task with no plan then goes into a new plan, and `add` prints the plan's uid.
- The tasks of a plan give one `[watch]` bullet together, when all of them have ended. A pane that exits, restarts or is gone, or is idle with a pending task, still gives its own bullet.
- When that bullet names waiting or pending tasks, set only the ended tasks `done`. Tell the person which task waits for them. Send each pending task when it is ready. Do not report the plan yet: the bullet comes again.

## Work folders

- `add` prints the row's folder and result path. `--send` and `ledger send` add both to the task text: do not put them in `--task`.
- The result is `result.md`. The notes of a plan are `plan.md` in the plan's folder. All else for the task goes in its folder too.
- If the child cannot write outside its repository, use a path in that repository. Record it with `skiff ledger update UID --result PATH`.
- `--ref TEXT` stores a URL or a ticket key. Skiff does not act on it.

## `[watch]` bullets and notices

- A gone pane cannot be marked seen.
- `Closed KIND UID with no report` comes once. Tell the person what it names.
