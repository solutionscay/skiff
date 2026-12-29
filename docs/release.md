# Release Skiff

Select the components to release. Each component has its own version and GitHub draft.

| Target | Tag | Version source | Publication |
| --- | --- | --- | --- |
| `server` | `server-vX.Y.Z` | `crates/skiffd/Cargo.toml` and `crates/skiff-core/Cargo.toml` must agree | Prerelease |
| `tauri` | `tauri-vX.Y.Z` | Root `Cargo.toml`, under `[workspace.package]` | Latest |
| `gpui` | `gpui-vX.Y.Z` | `apps/gpui/Cargo.toml`, under `[package]` | Prerelease |

`both` selects the two desktop apps. `all` also selects the server. Each selected
version advances from its own value. Legacy `vX.Y.Z` tags still build a combined
Tauri and server draft with the workspace version. Only Tauri and legacy releases
can own GitHub Latest, `latest.json`, the stable desktop downloads and the
compatible `releases/latest/download/install.sh`.

## Prepare a release

Use Python 3.11 or newer. Set `PYTHON=python3.12` if needed. Start with a clean
`main` at `origin/main` and fetch tags before planning. The script uses local
history. It never pushes, commits or publishes.

```sh
git fetch origin main --tags
scripts/release.sh server --dry-run
scripts/release.sh tauri
scripts/release.sh gpui
scripts/release.sh both
scripts/release.sh all
```

These commands only print the plan. The default bump is `patch`. Use `minor`
or `major` only on request. To specify an exact higher version, replace
`X.Y.Z` in `scripts/release.sh gpui X.Y.Z --prepare`. Use one target for
an exact version.

Check server changes against the last server tag, including the CLI, Host
and bundle scripts. If the shipped server changed, select `server` or `all`.
A desktop selection leaves the server version unchanged. Check the protocol
and restart requirements before rollout. Never change `PROTOCOL` during prep.

For a coordinated patch, use the following sequence. Substitute the selected
target for `all` in both script calls.

```sh
scripts/release.sh all --prepare
git diff
git commit -am "release: prepare all components"
```

Preparation runs the host boundary check before and after the edits. Tauri
also updates `apps/desktop/package.json` and the AppStream release date.
Cargo refreshes lockfiles offline. The GPUI lockfile tracks shared dependencies
even on a server or Tauri bump. Check the diff for unrelated changes.
If preparation fails, inspect any partial edits before retrying.

Run the release checks in the [release skill](../.agents/skills/release/SKILL.md)
once on this commit. After they pass, preview and create local annotated tags.

```sh
scripts/release.sh all --tag --dry-run
scripts/release.sh all --tag
```

`--tag` uses the current versions without a bump. Keep the printed changelog
ranges. Each starts at the highest merged version tag for that component.
Before the first dedicated tag, Tauri and server use the last legacy tag.
GPUI starts with its own history. Review `git log --oneline RANGE` for each
range. Exclude changes that do not affect the component. Check that the base
was published, since a local tag can still have a draft.

## Roll out the server first

Replace each `X.Y.Z` below with the version for that target. Run only the
commands for selected components. Push only with operator approval.
Each tag push starts a draft build. Do not repeat it by manual dispatch.

```sh
git push origin main
git push origin refs/tags/server-vX.Y.Z
gh run list --workflow release.yml
gh run watch RUN_ID --exit-status
gh release view server-vX.Y.Z --json isDraft,isPrerelease,assets
```

Check the Linux and macOS server archives for x86_64 and aarch64, their
signatures, `SHA256SUMS`, its signature and `install.sh`. Check the draft
notes. Publish only with explicit approval.

```sh
gh release edit server-vX.Y.Z --draft=false --prerelease --latest=false
```

Confirm that the matching server installer and bundles are public before
pushing desktop tags. This also applies to the first rollout. A Tauri draft
uses the installer for its pinned server version. If the server is unchanged,
verify the existing release and skip server preparation and publication.

```sh
git push origin refs/tags/tauri-vX.Y.Z
git push origin refs/tags/gpui-vX.Y.Z
```

Watch each run and check the drafts. Tauri needs signed updater packages,
`latest.json` with working asset names, the matching `install.sh` and the aliases
`Skiff_amd64.deb`, `Skiff_x86_64.rpm`, `Skiff_amd64.AppImage` and `Skiff_aarch64.dmg`.
Check GPUI against the feed requirements below. Set notes separately with
`gh release edit TAG --notes-file FILE`. After explicit approval for each release,
publish the selected drafts.

```sh
gh release edit tauri-vX.Y.Z --draft=false --latest
gh release edit gpui-vX.Y.Z --draft=false --prerelease --latest=false
```

## Manual builds

Run `release.yml` with a target and mode. `test` produces workflow artifacts.
`draft` requires existing remote tags for every selected component at the
dispatch commit. Use trusted `main` for drafts. For a single component
you can also use its matching release tag on the history of `main`. Check for existing drafts
and active builds first. Use a single target if another draft already exists.

```sh
gh workflow run release.yml --ref main -f target=tauri -f mode=test
gh workflow run release.yml --ref main -f target=gpui -f mode=test
gh workflow run release.yml --ref main -f target=server -f mode=test
gh workflow run release.yml --ref main -f target=both -f mode=test
gh workflow run release.yml --ref main -f target=all -f mode=test
gh workflow run release.yml --ref main -f target=server -f mode=draft
gh workflow run release.yml --ref main -f target=tauri -f mode=draft
gh workflow run release.yml --ref main -f target=gpui -f mode=draft
gh workflow run release.yml --ref main -f target=both -f mode=draft
gh workflow run release.yml --ref main -f target=all -f mode=draft
```

An `all` draft uses the installer from the same build. Publish the server first.
GPUI tests require upstream `main` or a matching `gpui-vX.Y.Z` tag on its
history. Run `both` and `all` on `main`. The first Mac test requires the same
[Apple signing credentials](../apps/gpui/macos/README.md) as a draft.
It uploads a notarized DMG and a ZIP of the stapled app. The test app uses
a separate bundle ID and has no update feed.

The dispatcher calls `release-gpui.yml` with string inputs `mode` and
`tag=gpui-vX.Y.Z`. Both calls have read access and pass the Apple secrets by
name. Only the draft call passes the Sparkle signing secret. The separate
`gpui-draft` job in `release.yml` needs write access to create a draft
after validation. No workflow publishes a versioned draft.

## GPUI feeds

Track the Sparkle public key in `apps/gpui/updater.pub`. Use one line of
standard padded base64 for the 32-byte Ed25519 public key. Linux embeds it
at compile time. Mac drafts embed it in `Info.plist`. Promotion verifies both
signatures with the copy on `main`. Keep the key stable across releases.

Configure the matching `SPARKLE_PRIVATE_KEY` as an Actions secret.
Use signing only in trusted release jobs. Keep private keys out of
commands, build artifacts and logs.

Verify the four `skiff-gpui-X.Y.Z-linux-x86_64` packages (`.tar.gz`, `.deb`,
`.rpm`, `.AppImage`) and the two `skiff-gpui-X.Y.Z-macos-aarch64` files
(`.dmg`, `.zip`). The Linux manifest has a top-level `version` and a
`linux.x86_64` object. Each of `tar.gz`, `deb`, `rpm` and `AppImage` contains
`url` and `sha256`. Sparkle `sign_update` signs the exact manifest bytes.
`latest-gpui.json.sig` contains the base64 Ed25519 signature.

After explicit GPUI publication, check `promote-gpui.yml`. It verifies the
assets before updating the rolling `gpui-channel` prerelease. Check the public
files at `https://github.com/solutionscay/skiff/releases/download/gpui-channel/`.

- macOS reads `appcast.xml`.
- Linux reads `latest-gpui.json` and `latest-gpui.json.sig`.

Confirm that the feeds point to the published version and GitHub Latest
still points to Tauri or a legacy release.

## Historical server builds

```sh
scripts/released-bin.sh --dry-run server-vX.Y.Z
scripts/released-bin.sh server-vX.Y.Z
scripts/released-bin.sh v2.3.3
```

Replace `X.Y.Z` with a published server version. The preview prints the archive
URL. A bare number still selects a legacy tag. The default is `v2.3.3`.
The helper checks the archive against `SHA256SUMS` on download and prints
the cached directory. Set `SKIFF_RELEASED_CACHE` to change the cache root.
