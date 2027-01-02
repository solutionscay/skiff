---
name: release
description: Prepare, check, build, draft or publish a Skiff server, GPUI or Tauri release.
---

# Release Skiff

Use the [release guide](../../../docs/release.md) for host setup, versions,
package names and recovery. Build server and GPUI locally from Linux.
Use the hybrid workflow for signing, notarization and publication. It accepts
only prebuilt binaries at the current upstream main commit. Leave all signing
credentials in GitHub. Classic uses its own release workflow.

Check `scripts/local-release/run.py status` first. The operator or Skipper
can run `scripts/local-release/run.py hold` on the Linux release account.
The driver stops at the next checkpoint. Report the stop. Never clear a
hold or restart a stopped build on your own. Wait for explicit instructions.
`scripts/local-release/run.py resume` only clears the hold. Check completed
steps before repeating any command.

1. Identify the requested components. Ask if unclear. Raise only the patch
   unless the operator names a version. In `scripts/local-release/run.py`,
   `both` selects server and GPUI. In `scripts/release.sh`, `both` selects
   Tauri and GPUI, and `all` includes server.
2. Start on clean, current `main` with full tag history. Run
   `scripts/release.sh TARGET --dry-run`. Record each changelog range.
   Check shipped server changes since the last `server-v*` release or the
   last legacy `v*` before that. Ignore test-only changes. Report any
   dependency before adding a component. If `PROTOCOL` changed, report
   that users with live sessions must restart skiffd. Never raise it as a
   release step.
3. Run `scripts/local-release/run.py check COMPONENT` for the local targets.
   Stop on missing prerequisites. For an unsigned trial on either host, use
   `check COMPONENT --trial linux` or `build COMPONENT --trial macos` with
   the same driver. Trials cannot supply inputs to a release.
   Run `scripts/release.sh TARGET --prepare` or
   `scripts/release.sh TARGET X.Y.Z --prepare` for one exact version.
   Follow the guide for a joint server and GPUI bump. Review manifests
   and locks. Commit only the reviewed changes.
4. Run `scripts/local-release/run.py build COMPONENT` on the release commit.
   The full suite runs once by default. If the operator asks for a quick
   GPUI-only release, offer
   `scripts/local-release/run.py build gpui --skip-tests` to skip the full suite.
   Both commands build on Linux and the Mac mini, then verify the unsigned
   packages. The driver creates a short clone under `/tmp` and removes it
   on exit. Stop on failure. After approval and correction, repeat the same
   command. Keep the printed commit, output path and
   component selection. Use `verify COMPONENT` to recheck local files.
   For Classic alone, use the manual checks below.
5. Preview `scripts/release.sh TARGET --tag --dry-run`. Check each version
   and range. Create local annotated tags with `scripts/release.sh TARGET --tag`.
   With authorization, use `scripts/local-release/run.py push main`, then
   `scripts/local-release/run.py push refs/tags/COMPONENT-vX.Y.Z` for each
   approved tag. Direct Git commands bypass the hold. Verify the exact public server installer
   before pushing a Classic tag.
6. Write `server.md` or `gpui.md` in the printed artifact directory.
   Supply both for a joint build. Group changes by area under `## Changes`.
   Include PR numbers, skiffd version, protocol, restart requirements and
   `Guides and downloads: https://skiff.solutionscay.com/`. Link the Full
   Changelog from the previous published component tag. For the first
   GPUI release link the tag history.
7. When authorized to draft, run `scripts/local-release/run.py draft COMPONENT`.
   Keep upstream main and the tags pinned through publication. The driver
   uploads the verified inputs to unpublished drafts, then waits for Actions
   to sign, notarize and verify the final assets. Check the notes, signatures,
   updater links and the prerelease flag of each draft. Confirm no unsigned Mac archive remains.
   Keep the local records. Never publish an input draft manually.
   **Stop at drafts unless publication has explicit approval.**
8. Run `scripts/local-release/run.py publish COMPONENT` only for approved
   releases. A joint publish processes server first. Inspect a failure before
   repeating the same command to resume. Verify the public
   installer and the rolling `gpui-channel` feeds as applicable. A published
   GPUI release is a normal release and owns GitHub Latest. It carries
   Classic's `latest.json` and the server `install.sh`. Server releases stay
   prereleases. A Classic release never takes Latest.

Never delete, replace or move a version tag or release without explicit approval.

## Manual checks for releases without a local build

Run once on the release commit. Use Python 3.11+, Node 22.6+, sqlite3 and
the default Cargo targets. Run outside `skiff-sessions.slice`. From a Skiff
pane, start `systemd-run --user --scope --slice=app.slice --collect bash`
before clearing the variables. Stop on any failure.

```sh
export CARGO_BUILD_JOBS=8
unset SKIFF_SOCKET SKIFF_SESSION SKIFF_SHELL XDG_RUNTIME_DIR
cargo test --workspace --no-fail-fast &&
  (cd apps/desktop && pnpm test) &&
  python3 scripts/host-boundary/check.py &&
  python3 -m unittest discover -s scripts/host-boundary -p 'test_*.py'
```
