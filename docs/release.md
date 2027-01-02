# Release Skiff

Select the components to release. Each component has its own version and GitHub draft.

| Target | Tag | Version source | Publication |
| --- | --- | --- | --- |
| `server` | `server-vX.Y.Z` | `crates/skiffd/Cargo.toml` and `crates/skiff-core/Cargo.toml` must agree | Prerelease |
| `tauri` | `tauri-vX.Y.Z` | Root `Cargo.toml`, under `[workspace.package]` | Release, not Latest |
| `gpui` | `gpui-vX.Y.Z` | `apps/gpui/Cargo.toml`, under `[package]` | Latest |

Use `scripts/local-release/run.py` on Linux for server and GPUI. Linux and
the Mac mini compile every Skiff binary. GitHub Actions verifies the inputs,
signs the packages and handles publication. Neither build host needs signing keys.

| Stage | Linux command for a joint release |
| --- | --- |
| Check hosts | `scripts/local-release/run.py check both` |
| Test and build the release commit | `scripts/local-release/run.py build both` |
| Recheck cached files | `scripts/local-release/run.py verify both` |
| Sign and stage after an approved tag push | `scripts/local-release/run.py draft both` |
| Publish after explicit approval | `scripts/local-release/run.py publish both` |

Use `server` or `gpui` in place of `both` for a single component. Use the
same selection throughout. Each remote command prints the Actions run URL
and waits for the result. A joint release processes server first.

Only a GPUI release owns GitHub Latest. Publication makes the GPUI release a
normal release and marks it Latest. Server releases stay prereleases. A Tauri
(Skiff Classic) release is a normal release that never takes Latest.

Installed Classic apps read `releases/latest/download/latest.json`, and the
guides use `releases/latest/download/install.sh`. To keep both addresses
working, publication copies two files to the GPUI release before it becomes
public: `latest.json` from the newest published Classic release and
`install.sh` from the newest published server release. The copies have the
same bytes as the originals. The Classic feed names its own release in each
package address and holds each package signature, so Classic apps get the
Classic update. These two files are not GPUI assets. The feed checks ignore them.

| Command | Meaning of `both` |
| --- | --- |
| `scripts/local-release/run.py` | Server and GPUI |
| `scripts/release.sh` and the Release workflow | Tauri and GPUI. Use `all` to include the server. |

## Hold or resume a release

The operator or Skipper can set a hold from another pane on the Linux
release host. Use the same account as the driver.

```sh
scripts/local-release/run.py hold
scripts/local-release/run.py status
```

The file `~/.cache/skiff/local-release/HOLD` applies to all checkouts and
components for that account. The driver checks it before each phase.
A hold stops the command at the next checkpoint with a nonzero exit.
The message names the phase and gives the resume command. Work already
started can finish, including parallel builds and GitHub Actions runs.

Use `scripts/release.sh TARGET --tag` and `scripts/local-release/run.py push`
for release refs. Each tag and push has its own checkpoint. Direct Git
commands bypass the hold.

**An agent must never restart a stopped build on its own.** Report the
stop and wait for explicit instructions. After approval, clear the hold
with `scripts/local-release/run.py resume`. This only removes the file.
Check which steps completed. Repeat the stopped command at the same commit
with the same options when authorized.

## Set up the release hosts

Use trusted release accounts. Keep keys outside the repository, output and logs.
Do not forward agents or credentials. Configure each host separately.

- **Linux x86_64** needs Git, SSH, Python 3.11+, Rust, sqlite3, Node 22.6+
  and pnpm with the desktop dependencies installed. Use the default Cargo
  targets. Authenticate `gh` for repository Contents and Actions read and write.
  Set `PYTHON` for `release.sh` if needed.
- **Linux server** needs stable Rust with the x86_64 and aarch64
  `unknown-linux-musl` targets, Zig 0.17.0, cargo-zigbuild 0.24.0.
- **Linux GPUI** needs Rust 1.101.0, clang, CMake,
  pkg-config and the [Linux build and package dependencies](../scripts/local-release/linux.sh).
  Use a glibc 2.39 or older build environment. Put the x86_64 `appimagetool`
  on PATH. Set `APPIMAGE_RUNTIME_FILE` to the absolute path of the x86_64
  type 2 runtime. Set `APPIMAGETOOL_SHA256` and `APPIMAGE_RUNTIME_SHA256`
  to the trusted lowercase hex digests of those files.
- **Mac** needs Apple Silicon, Git, Xcode with its SDK, Python 3,
  rustup and native Rust 1.101.0. Add both Apple Darwin Rust targets for
  server builds. Verify the SSH host key and configure batch login from
  Linux. Make the tools available to noninteractive SSH sessions. Keep
  shell startup output off stdout.
- **Mac GPUI** needs Python 3.9+, working Metal tools and `codesign` to
  strip ad hoc linker signatures from disposable copies. The mini returns
  a single `.unsigned.tar` with four thin arm64 executables, `skiff-gpui`,
  `skiff`, `skiffd` and `skiff-host`. The mini needs no Keychain access.

The [hybrid workflow](../.github/workflows/hybrid-release.yml) must be on
upstream `main`. It uses the existing Actions secrets. Server uses
`SKIFF_SERVER_SIGNING_KEY`. GPUI uses `APPLE_CERTIFICATE`,
`APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`, `APPLE_ID`,
`APPLE_PASSWORD`, `APPLE_TEAM_ID` and `SPARKLE_PRIVATE_KEY`. Keep these
values in GitHub. Do not put credentials in notes or package inputs.

Set the Mac build host in the Linux shell that runs the driver. Replace
`<mini address>` with the SSH destination.

```sh
export SKIFF_MAC_HOST='<mini address>'
```

Use a hostname, IPv4 address or SSH host alias. Configure the user and
port in SSH config. Both checks and builds require a known host key.

## Try packages on one host

Use a clean, full clone at a trusted commit on any branch. Trials pin
`HEAD` and run only the selected platform's prerequisites and package
checks. Linux trials need no Mac. Mac trials need SSH from Linux
and no Linux packaging tools. Neither requires publisher credentials.

```sh
scripts/local-release/run.py check both --trial linux
scripts/local-release/run.py build both --trial linux
scripts/local-release/run.py check both --trial macos
scripts/local-release/run.py build both --trial macos
```

Either platform accepts `server`, `gpui` or `both`.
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

App updates reload skiffd automatically. When the app starts, or finds a
newer skiffd beside it after an update in place, it reloads the running
skiffd onto its bundled one and keeps every session. The handover format
decides, not the protocol number: a `PROTOCOL` bump alone needs no restart.
Only a new `HANDOVER` format that the new skiffd cannot read
(`crates/skiffd/src/session/reload.rs`), or a daemon too old to hand over,
makes people restart skiffd. Say so in the release notes.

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

For a quick GPUI-only release at the operator's request, run
`scripts/local-release/run.py build gpui --skip-tests`. The driver records
the commit in `gpui/skipped-tests` under the release cache for that commit.
Verify, draft and publish report the skipped tests. A normal GPUI build
clears the record. Server and joint releases require all three test results.
Package verification still runs, and `release.sh --prepare` runs the host-boundary check.

By default, build runs the Rust workspace tests, `pnpm test` in
`apps/desktop`, and `python3 scripts/host-boundary/check.py` with its unit tests,
in parallel once per commit. The workspace runner uses Cargo to build all test binaries,
runs up to four at a time in their package directories, then runs Cargo
doctests. To reproduce a failure with Cargo alone, run
`CARGO_BUILD_JOBS=8 cargo test --workspace --no-fail-fast`.

The driver sets `CARGO_BUILD_JOBS=8`, clears the Skiff session variables and
uses an app scope from a Skiff pane. A failed test stops the release.

The driver builds Linux and macOS packages in parallel. It prints the log
path for each build beside the platform name. If either build fails, the
driver waits for both to finish and reports each failure. An authorized
retry with the same command reuses completed packages.

For `check` and `build`, including trials, the driver clones the pinned
commit under `/tmp/skr-<id>/src` on Linux. Tests use the short parent
directory as `TMPDIR` so Unix socket paths fit. Page tests use the desktop
dependencies installed in the original checkout. The driver removes the
temporary directory and its Cargo target on exit, including on a hold.
Allow space in `/tmp` for the build.

The driver sends Git objects reachable from the pinned commit over SSH.
It creates and reuses
`~/.cache/skiff/local-release/source` on the Mac. Reserve that path for the
driver. It refuses unmarked or dirty checkouts. The Mac retains its Cargo
targets. Leave the checkout unchanged during a run.

After both builds succeed, the driver checks package names, archive contents
and SHA-256 digests. It stops before any GitHub write. Successful checks
and completed platform packages stay cached.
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
scripts/local-release/run.py push main
scripts/local-release/run.py push refs/tags/gpui-vX.Y.Z
scripts/local-release/run.py draft gpui
```

Tag pushes for server and GPUI do not start builds. Keep upstream `main`
at the release commit through publication. The driver checks each annotated
tag object and target. It pins the component version, full commit, draft ID,
notes digest and SHA-256 of every input. It uploads only the expected packages
to unpublished prerelease drafts. The workflow request contains pins only.

Actions reads inputs by ID and verifies their hashes before signing.
For server, it checks all four archives against the source, protocol and
manifests. It signs them and `SHA256SUMS` with minisign and generates
`install.sh`. For GPUI, it validates the Linux packages and reads exactly
four Mac binaries into a private directory. The macOS job runs
`apps/gpui/macos/package.sh` with the existing Apple and Sparkle secrets.
It signs and notarizes the app and DMG and signs the ZIP and Linux manifest.
No job in this workflow compiles Skiff or runs a supplied program.

A separate job verifies the signed outputs and stages missing assets. It
removes the pinned unsigned Mac archive before it accepts the draft. Inspect
each draft. Server needs four archives, five signatures, `SHA256SUMS`,
`skiff-server.pub` and `install.sh`. Check GPUI against the feed list below.
Keep the local draft and signed records beside the artifact directory.

**Stop at drafts until the operator explicitly approves publication.**
Never publish an input draft from the GitHub UI.

```sh
scripts/local-release/run.py publish gpui
```

`publish both` requires approval for both releases. Actions checks the
successful signing run, exact asset set, digests and signatures again before
publishing. A server release stays a prerelease. A GPUI release gets the
Classic `latest.json` and the server `install.sh`, becomes a normal release
and takes GitHub Latest. Actions then promotes the GPUI feeds. Check that
GitHub Latest is the new GPUI release, and check
`releases/latest/download/latest.json`, the public server installer and the feeds.

### Resume a release

Repeat the same command with the same commit, selection, notes and cache.
It resumes incomplete uploads or follows the matching workflow. After a
failure, inspect the run before retrying. A retry requests the failed jobs
again. Signed job artifacts are retained for seven days. A retry can finish
feed promotion after publication. If pins differ, the cache is lost or
the signing artifact needed for a retry has expired, stop and inspect the
draft. Never replace a tag or overwrite mismatched assets.

## Classic

For Tauri alone, run `scripts/release.sh tauri --prepare`. Commit the reviewed
changes. Run the [release checks](../.agents/skills/release/SKILL.md) on
that commit. Then run `scripts/release.sh tauri --tag`.
Confirm the exact pinned server installer is public before pushing the
Tauri tag with `scripts/local-release/run.py push refs/tags/tauri-vX.Y.Z`.
An approved `tauri-vX.Y.Z` push starts `release.yml`. Legacy
`vX.Y.Z` tags still build combined Tauri and server drafts. Check signed
updater packages, `latest.json`, `install.sh` and the aliases
`Skiff_amd64.deb`, `Skiff_x86_64.rpm`, `Skiff_amd64.AppImage` and
`Skiff_aarch64.dmg`. Set notes with `gh release edit TAG --notes-file FILE`.
Only after approval use `gh release edit tauri-vX.Y.Z --draft=false --latest=false`.
GitHub Latest stays on the GPUI release.

Classic builds read their feed from the rolling `classic-channel` prerelease
first, then from `releases/latest/download/latest.json`. Older installs read
only the second address. After you publish a Classic release, give both
addresses its feed:

```sh
gh release download tauri-vX.Y.Z --pattern latest.json --dir feed
gh release upload classic-channel feed/latest.json --clobber
gh release upload "$(gh release view --json tagName --jq .tagName)" feed/latest.json --clobber
```

The last command writes to the GPUI release that owns Latest. Check both
addresses after the uploads.

## GPUI feeds

Track the Sparkle public key in `apps/gpui/updater.pub`. Use one line of
standard padded base64 for the 32-byte Ed25519 public key. Linux embeds it
at compile time. Mac drafts embed it in `Info.plist`. Promotion verifies both
signatures with the copy on `main`. Keep the key stable across releases.

Verify the four `skiff-gpui-X.Y.Z-linux-x86_64` packages (`.tar.gz`, `.deb`,
`.rpm`, `.AppImage`) and the two `skiff-gpui-X.Y.Z-macos-aarch64` files
(`.dmg`, `.zip`). The other three assets are `appcast.xml`,
`latest-gpui.json` and `latest-gpui.json.sig`. The appcast contains the
Sparkle ZIP signature. The Linux manifest has a top-level `version` and a
`linux.x86_64` object. Each of `tar.gz`, `deb`, `rpm` and `AppImage` contains
`url` and `sha256`. Sparkle signs the exact manifest bytes.
`latest-gpui.json.sig` contains the base64 Ed25519 signature.

Publication downloads and verifies the published assets before it updates
the rolling `gpui-channel` prerelease. Check the public files at
`https://github.com/solutionscay/skiff/releases/download/gpui-channel/`.

- macOS reads `appcast.xml`.
- Linux reads `latest-gpui.json` and `latest-gpui.json.sig`.

Confirm that the feeds point to the published version and that GitHub Latest
is the new GPUI release with `latest.json` and `install.sh`.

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
