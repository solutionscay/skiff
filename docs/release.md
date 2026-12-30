# Release Skiff

Select the components to release. Each component has its own version and GitHub draft.

| Target | Tag | Version source | Publication |
| --- | --- | --- | --- |
| `server` | `server-vX.Y.Z` | `crates/skiffd/Cargo.toml` and `crates/skiff-core/Cargo.toml` must agree | Prerelease |
| `tauri` | `tauri-vX.Y.Z` | Root `Cargo.toml`, under `[workspace.package]` | Latest |
| `gpui` | `gpui-vX.Y.Z` | `apps/gpui/Cargo.toml`, under `[package]` | Prerelease |

Run server and GPUI releases from Linux with `scripts/local-release/run.py`.
Only Tauri (Skiff Classic) and legacy releases can own GitHub Latest,
`latest.json`, stable desktop downloads and `releases/latest/download/install.sh`.

| Command | Meaning of `both` |
| --- | --- |
| `scripts/local-release/run.py` | Server and GPUI |
| `scripts/release.sh` and the Release workflow | Tauri and GPUI. Use `all` to include the server. |

## Set up the release hosts

Use trusted release accounts. Keep keys outside the repository, output and logs.
Do not forward agents or credentials. Configure each host separately.

- **Linux x86_64** needs Git, SSH, Python 3.11+, Rust, sqlite3, Node 22.6+
  and pnpm with the desktop dependencies installed. Use the default Cargo
  targets. Authenticate `gh` for GitHub release writes.
  Set `PYTHON` for `release.sh` if needed.
- **Linux server** needs stable Rust with the x86_64 and aarch64
  `unknown-linux-musl` targets, Zig 0.17.0, cargo-zigbuild 0.24.0 and minisign.
  Set `SKIFF_SERVER_SIGNING_KEY_FILE` to the absolute path of the private
  minisign key that matches the server public key. Use mode 0600.
- **Linux GPUI** needs Rust 1.101.0, Python `cryptography`, clang, CMake,
  pkg-config and the [Linux build and package dependencies](../scripts/local-release/linux.sh).
  Use a glibc 2.39 or older build environment. Put the x86_64 `appimagetool`
  on PATH. Set `APPIMAGE_RUNTIME_FILE` to the absolute path of the x86_64
  type 2 runtime. Set `APPIMAGETOOL_SHA256` and `APPIMAGE_RUNTIME_SHA256`
  to the trusted lowercase hex digests of those files. Set
  `SPARKLE_PRIVATE_KEY_FILE` to an absolute mode 0600 file with the base64
  Ed25519 seed or seed plus public key matching `apps/gpui/updater.pub`.
- **Mac** needs Apple Silicon, Git, Xcode with its SDK, Python 3,
  rustup and native Rust 1.101.0. Add both Apple Darwin Rust targets for
  server builds. Verify the SSH host key and configure batch login from
  Linux. Make the tools available to noninteractive SSH sessions. Keep
  shell startup output off stdout.
- **Mac GPUI** needs Python 3.9+, Metal, an unlocked signing keychain and
  access to Apple notarization. Export `APPLE_SIGNING_IDENTITY` (full
  Developer ID Application name) and `APPLE_NOTARY_PROFILE` (stored
  notarytool profile name) in the Mac SSH environment. Store the matching
  Sparkle signing key as a generic password in Keychain with service
  `skiff-gpui-sparkle` and account `$USER`. Allow the release account to
  sign unattended. The Mac signs and notarizes the app and DMG. It signs
  the ZIP of the stapled app with Sparkle.

SSH defaults to `mac-mini.local`. On this LAN, use the verified address
when mDNS fails. Set it in the Linux shell that runs the driver.

```sh
export SKIFF_MAC_HOST=192.168.1.55
```

Use a hostname, IPv4 address or SSH host alias. Configure the user and
port in SSH config. Both checks and builds require a known host key.

## Try packages on one host

Use a clean, full clone at a trusted commit on any branch. Trials pin
`HEAD` and run only the selected platform's prerequisites and package
checks. Linux trials need no Mac. Mac server trials need SSH from Linux
and no Linux packaging tools. Neither requires publisher credentials.

```sh
scripts/local-release/run.py check both --trial linux
scripts/local-release/run.py build both --trial linux
scripts/local-release/run.py check server --trial macos
scripts/local-release/run.py build server --trial macos
```

On Linux, substitute `server` or `gpui` for `both` to test one component.
Mac GPUI requires signing and notarization. Use a full build for it.
Each trial build prints a fresh directory under
`~/.cache/skiff/local-release/trials/` with unsigned packages and
`checksums.json`. Release commands ignore these files. Run the full
release checks and build on `main` before drafting.

## Prepare the commit

Start on clean `main` at `origin/main` with full history. The examples release
GPUI. Substitute `server` for a server release.

```sh
git fetch origin main --tags
scripts/release.sh gpui --dry-run
scripts/local-release/run.py check gpui
```

The check reads prerequisites on both hosts and checks GitHub CLI credentials. It does not create a checkout,
build, sign or write to GitHub. Check shipped server changes since the last
`server-v*` tag (initially the last legacy `v*`). Include the CLI, Host and
bundle scripts. Confirm any additional server release with the operator.
Check protocol changes and restart requirements. Never bump `PROTOCOL`
for a release.

```sh
scripts/release.sh gpui --prepare
git diff
git commit --only -m "release: prepare GPUI" -- apps/gpui/Cargo.toml apps/gpui/Cargo.lock
scripts/release.sh gpui --tag --dry-run
```

Use a patch unless the operator specifies a version. For an exact version
use `scripts/release.sh gpui X.Y.Z --prepare`. Preparation checks the host
boundary and refreshes lockfiles offline. For server, review and commit both
server manifests, `Cargo.lock` and `apps/gpui/Cargo.lock` as applicable.
Review partial changes after a failure. Tauri also updates its desktop
package version and AppStream date.

To prepare server and GPUI together without changing Tauri, preview each
target separately. Apply the two planned version changes to the three
manifests in one commit. Refresh both locks before committing.

```sh
CARGO_BUILD_JOBS=8 cargo metadata --offline --format-version 1 >/dev/null
CARGO_BUILD_JOBS=8 cargo metadata --offline --format-version 1 --manifest-path apps/gpui/Cargo.toml >/dev/null
```

Preview each tag separately. Save each changelog range. Check the previous
tag against published releases. A local tag can still have a draft.

## Build and resume

```sh
scripts/local-release/run.py build gpui
```

Use `build both` when both versions are ready at the same commit. Keep the
same component selection for all later commands. Each run prints the full
commit and the flat output directory.

```sh
out="$HOME/.cache/skiff/local-release/$(git rev-parse HEAD)/gpui/artifacts"
```

Build runs `cargo test --workspace --no-fail-fast`, `pnpm test` in
`apps/desktop` and `python3 scripts/host-boundary/check.py` once per commit.
It sets `CARGO_BUILD_JOBS=8`, clears the Skiff session variables and
uses an app scope from a Skiff pane. It stops on failure. Linux uses the current checkout. The driver sends
Git objects reachable from the pinned commit over SSH. It creates and reuses
`~/.cache/skiff/local-release/source` on the Mac. Reserve that path for the
driver. It refuses unmarked or dirty checkouts. Both hosts retain Cargo
targets. Leave the checkout unchanged during a run.

Build checks package names and SHA-256 digests, then runs local verification
and signing. It stops before any GitHub write. Repeat the same command to
resume. Successful checks and completed platform packages stay cached.
A changed package stops the run. Inspect it before moving any files aside.
If SSH stops during a build, confirm the Mac build has exited before removing
a stale empty `~/.cache/skiff/local-release/lock` directory on the Mac.
To repeat local verification and restore missing files without building, run
`scripts/local-release/run.py verify gpui`.

## Draft and publish

Write reviewed notes to `$out/gpui.md` or `$out/server.md`. For `both`,
put both files in the same `both/artifacts` directory. Group changes by
area under `## Changes`. Include PR numbers, the skiffd version, protocol,
restart requirements and `Guides and downloads: https://skiff.solutionscay.com/`.
Link the Full Changelog from the previous published component tag. For the
first GPUI release, link the tag history.

After the checks pass, create annotated tags for the selected versions.
For a joint build run `--tag` separately for server and GPUI. Push only
with approval. Replace `X.Y.Z` with the selected version.

```sh
scripts/release.sh gpui --tag
git push origin main
git push origin refs/tags/gpui-vX.Y.Z
scripts/local-release/run.py draft gpui
```

Server and GPUI tag pushes do not start builds. Draft verifies the upstream
tag, commit, notes and assets. Repeat it to complete missing uploads.
Inspect each draft. Server needs four archives (Linux and macOS, x86_64
and aarch64), minisign signatures, signed `SHA256SUMS`, the public key and
`install.sh`. Check GPUI against the feed requirements below.

**Stop at the draft until the operator approves publication.** Then run

```sh
scripts/local-release/run.py publish gpui
```

`publish both` requires approval for both releases and processes server
first. Both remain prereleases. Repeat the same publish command to resume
interrupted feed promotion. Check the public installer and update feeds.

## Classic and fallback workflows

For Tauri alone, run `scripts/release.sh tauri --prepare`. Commit the reviewed
changes. Run the [release checks](../.agents/skills/release/SKILL.md) on
that commit. Then run `scripts/release.sh tauri --tag`.
Confirm the exact pinned server installer is public before pushing the
Tauri tag. An approved `tauri-vX.Y.Z` push starts `release.yml`. Legacy
`vX.Y.Z` tags still build combined Tauri and server drafts. Check signed
updater packages, `latest.json`, `install.sh` and the aliases
`Skiff_amd64.deb`, `Skiff_x86_64.rpm`, `Skiff_amd64.AppImage` and
`Skiff_aarch64.dmg`. Set notes with `gh release edit TAG --notes-file FILE`.
Only after approval use `gh release edit tauri-vX.Y.Z --draft=false --latest`.

### Manual Actions fallback

Use `release-gpui.yml` for GPUI alone. Use `release.yml` for Tauri, the server,
or a combined build. The `test` mode produces workflow artifacts.
`draft` requires existing remote tags for every selected component at the
dispatch commit unless you select a GPUI source tag. Use trusted `main` for drafts. For a single component
you can also use its matching release tag on the history of `main`. Check for existing drafts
and active builds first. Use a single target if another draft already exists.

```sh
gh workflow run release.yml --ref main -f target=tauri -f mode=test
gh workflow run release-gpui.yml --ref main -f mode=test -f platform=linux
gh workflow run release-gpui.yml --ref main -f mode=test -f platform=macos
gh workflow run release-gpui.yml --ref main -f mode=test -f platform=both
gh workflow run release.yml --ref main -f target=server -f mode=test
gh workflow run release.yml --ref main -f target=both -f mode=test
gh workflow run release.yml --ref main -f target=all -f mode=test
gh workflow run release.yml --ref main -f target=server -f mode=draft
gh workflow run release.yml --ref main -f target=tauri -f mode=draft
gh workflow run release-gpui.yml --ref main -f mode=draft -f platform=both
gh workflow run release.yml --ref main -f target=both -f mode=draft
gh workflow run release.yml --ref main -f target=all -f mode=draft
```

An `all` draft uses the installer from the same build. Publish the server first.
Run `both` and `all` on upstream `main`. Each calls the GPUI workflow once.

### GPUI workflow builds

Use upstream `main` or a matching GPUI tag on its history. The default platform
is `both`. A single-platform test runs only that build after the initial checks.
Mac tests require the same [Apple signing credentials](../apps/gpui/macos/README.md)
as drafts. They produce a notarized DMG and a ZIP of the stapled app.
The test app uses a separate bundle ID and has no update feed.

Drafts require both platforms. Linux and macOS build in parallel. After
notarization, the Mac job waits up to 30 minutes for the Linux job to succeed.
It checks the Linux packages against the manifest before signing it.
A failed job or timeout blocks the draft. Only the draft job can write
a release. It checks the tag and validates the assets again. Publication
requires a separate operator action.

To build an existing tag with a newer workflow, dispatch from `main` with
`-f source_tag=gpui-vX.Y.Z`. This option requires a remote tag on the history
of the dispatch commit and the same updater key. The builds use the exact
tagged commit. Validation uses the verifier from the dispatch commit.
Check for an active run or existing release before a draft.
Avoid running a local release and a workflow for the same tag.

## GPUI feeds

Track the Sparkle public key in `apps/gpui/updater.pub`. Use one line of
standard padded base64 for the 32-byte Ed25519 public key. Linux embeds it
at compile time. Mac drafts embed it in `Info.plist`. Promotion verifies both
signatures with the copy on `main`. Keep the key stable across releases.

For the Actions fallback only, configure the matching `SPARKLE_PRIVATE_KEY` as an Actions secret.
Use signing only in trusted release jobs. Keep private keys out of
commands, build artifacts and logs.

Verify the four `skiff-gpui-X.Y.Z-linux-x86_64` packages (`.tar.gz`, `.deb`,
`.rpm`, `.AppImage`) and the two `skiff-gpui-X.Y.Z-macos-aarch64` files
(`.dmg`, `.zip`). The Mac returns a raw base64 signature in `.zip.sig`.
The publisher verifies it and embeds it in the appcast. The sidecar stays
local. The Linux manifest has a top-level `version` and a
`linux.x86_64` object. Each of `tar.gz`, `deb`, `rpm` and `AppImage` contains
`url` and `sha256`. The Linux publisher signs the exact manifest bytes with the Sparkle key.
`latest-gpui.json.sig` contains the base64 Ed25519 signature.

Local publication verifies the assets and updates the rolling `gpui-channel`
prerelease. For manual Actions publication, dispatch `promote-gpui.yml`
from main with `-f tag=gpui-vX.Y.Z` after publication. Check the public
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
