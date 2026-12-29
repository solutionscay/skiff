---
name: release
description: Prepare, tag, check or publish a Skiff Tauri, GPUI or server release.
---

# Release Skiff

Use the [release guide](../../../docs/release.md) for commands, asset names,
manual builds and feed configuration.

1. Confirm the target from the request. If unclear, ask which component to
   release. Choose `tauri`, `gpui`, `server`, `both` (desktop apps) or `all`.
   Raise only the patch unless the operator specifies a version.
2. Start on clean, current `main` with full tag history. Run
   `scripts/release.sh TARGET --dry-run`. Record each changelog range.
   Tauri uses the workspace version. GPUI uses its own package version.
   Server uses the matching skiffd and skiff-core versions.
3. Check changes to the shipped server since the last `server-v*` release
   (initially the last legacy `v*`). Ignore test-only changes. If a new
   server is needed and the operator selected only desktop apps, report
   the dependency before changing scope. Never bump another component
   implicitly. If `PROTOCOL` changed, report that users with live sessions
   must restart skiffd. Never raise `PROTOCOL` as a release step.
4. Run `scripts/release.sh TARGET --prepare`. For an exact single version use
   `scripts/release.sh TARGET X.Y.Z --prepare`. Stop on any failure. Review
   the version files and lockfiles. Commit only the reviewed release changes.
5. Check the release commit.
   Run the full suite one time, on this commit, with `CARGO_BUILD_JOBS=8` and
   `unset SKIFF_SOCKET SKIFF_SESSION SKIFF_SHELL XDG_RUNTIME_DIR`, so no test reaches a live
   daemon. Run `cargo test --workspace --no-fail-fast`, all page tests (`cd apps/desktop &&
   pnpm test`) and `python3 scripts/host-boundary/check.py`.
   The suite needs the `sqlite3` program. It must run outside a Skiff session
   (`skiff-sessions.slice`), or two install tests fail. From a Skiff pane on Linux, put the
   commands in a script that does the `unset`, and start it with
   `systemd-run --user --scope --slice=app.slice --collect bash SCRIPT`. Do not unset the
   variables before `systemd-run`: it needs `XDG_RUNTIME_DIR`.
   With a separate `CARGO_TARGET_DIR`, also set `SKIFF_TEST_DAEMON=$CARGO_TARGET_DIR/debug/skiffd`
   and `SKIFF_TEST_CLI=$CARGO_TARGET_DIR/debug/skiff`, each an absolute path. The app's reload
   tests look in the default target directory without them.
   The page tests need Node 22 (`--experimental-strip-types`). If `node -v` shows an older
   version, put a Node 22 `bin` first in `PATH` for the run
   (here: `~/.local/node-v22.23.4-linux-x64/bin`). If a test fails, stop and report it.
6. Run `scripts/release.sh TARGET --tag --dry-run`. Verify the versions.
   Run `scripts/release.sh TARGET --tag` for local tags. Push only when
   authorized. Follow the server-first order in the guide. Verify the exact
   published server installer before a separate Tauri draft.
7. Watch each workflow. Report any failed job. Check each draft's assets,
   updater links and release flags. Use the previous published tag of that
   component for notes and the Full Changelog link. For the first GPUI
   release, link to the tag history. Group changes by area under `## Changes`.
   Include PR numbers, skiffd version, protocol and restart requirements.
   Include `Guides and downloads: https://skiff.solutionscay.com/`.
8. Stop at drafts unless the operator explicitly approves publication.
   Only Tauri and legacy releases may become Latest. Publish server and GPUI
   as prereleases with `--latest=false`. After GPUI publication, check the
   verified feeds on the rolling `gpui-channel` prerelease.

Never delete, replace or move a version tag or release without explicit approval.
