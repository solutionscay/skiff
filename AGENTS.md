# AGENTS.md

Instructions for coding agents (and any other contributor) working in this repository.

## Terminology

Read the [wiki Glossary](https://github.com/solutionscay/skiff/wiki/Glossary) before
changing anything under `apps/desktop/src` that touches the sidebar, the session tree, or
keyboard navigation — `sidebar.ts`, `keyboard.ts`, `keys.ts`, `view.ts`, `layout.ts`,
`terminal.ts`. It defines the terms this codebase uses for its own concepts (rail,
sidebar/tree, pane, split, group, region, roving item, and the current keybinding scheme),
so new code and comments stay consistent with the existing ones instead of inventing
competing names for the same thing.

## Design

**Use GPUI Kit for every new or changed screen and control in `apps/gpui`.**
Apply this rule to mockups, code and reviews. Load the `skiff-design` skill.

- Before you design or code, check Skiff's Kit wrappers first. Check the local
  exports of `gpui-kit` and `gpui-base` at the versions in `apps/gpui/Cargo.lock`.
- Reuse a suitable wrapper. Otherwise, use the Kit component directly.
  For time entry, use `gpui::base::TimeField` instead of chained menus.
- Keep the component's exact built-in behavior. Apply Skiff tokens through the Kit theme.
  Preserve keyboard navigation, focus handling and accessibility.
- Never imitate a control. If no component fits, state the missing capability
  and compose Kit primitives.

Read the [wiki Design page](https://github.com/solutionscay/skiff/wiki/Design) before
changing anything the user sees or presses: styles, menus, dialogs, keys, labels or
themes. Claude Code and Codex load the same rules as the `skiff-design` skill
(`.agents/skills/skiff-design`).

UI text states what something is or does: no commentary, caveats or predictions. The skill's Words section has the rule.

## Product rules

- Skiff wraps any terminal program. Do not add key tables or screen parsing for one agent
  to new features.
- A new feature never makes a person type a path, an ID or a command. Find the value or
  offer a picker. A field beside the picker can also take typed text.
- Change the ledger format in one step, in the migration that runs when `skiff` opens the
  ledger. Add no other code for the old format.
- Skiff never installs hooks in an agent and never changes an agent's own settings.

## README hero

The README hero has the same headline and tagline as the website home hero. When you
change one, change the other in the same task. Keep each hero image in `docs/readme/`. The
images can differ from the site. Check the headline, tagline and image paths with
`python3 scripts/hero-sync.py` (add `--live` to read the live site).

## Keys

Before you add or change a keyboard shortcut, load the `skiff-keys` skill
(`.agents/skills/skiff-keys`). It lists where each key lives and what to keep in step.

## Testing

A full test run uses too much CPU and takes too long. Run it only at release time.

- During a task, run only the tests for the code you changed:
  - the tests of one crate, filtered to the changed module or test file:
    `cargo test -p CRATE TEST_NAME`;
  - `npx tsc --noEmit -p apps/desktop`;
  - the page tests for the changed pages:
    `cd apps/desktop && node --experimental-strip-types --test tests/NAME.test.ts`.
- Do not run `cargo test --workspace` during a task.
- Run the full suite only when the operator asks for a release. Run it one time, on the
  release commit: `cargo test --workspace`, all page tests (`pnpm test` in
  `apps/desktop`) and the host-boundary check.
- When the operator requests a quick GPUI-only release, use
  `scripts/local-release/run.py build gpui --skip-tests` to skip the full suite.
- A release raises only the patch number, unless the operator names a version.
- Never stop, reload or replace the running skiffd, and never replace the installed `skiff`
  command. Test on your own `SKIFF_SOCKET`. Stop only processes you started, by process ID.
- Set `CARGO_BUILD_JOBS=8` for every cargo command.
- Use one worktree target for each task.
- Do not add tests by default. Add one test only when it guards the exact bug or rule of
  the task.
- The host-boundary check (`python3 scripts/host-boundary/check.py`) runs at release time.
  A task that adds or changes GPUI or Classic files runs it before it finishes. It needs Python 3.11+ (macOS `python3` is 3.9): use `python3.11` or
  `uv run --no-project --python 3.12 scripts/host-boundary/check.py`.

## Rust imports

A child module names its own imports. It does not write `use super::*;`.

- Import external items from their source: `use std::path::Path;`, `use anyhow::Result;`.
- Import items of the parent facade or a sibling by name: `use super::{Name, other};`.
- Do not add an import to a facade only for its children. A facade imports what its own code uses.
- A `tests` module may write `use super::*;`. A facade import that only tests use has `#[cfg(test)]`.

Why: a reader sees where each name comes from, and a child no longer breaks when the facade drops an import.

## Development

See the README's [Development](README.md#development) section for build and run
instructions, and its [Layout](README.md#layout) section for what lives where.
