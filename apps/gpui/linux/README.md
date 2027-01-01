# Linux packages for Skiff (GPUI)

Run from the repository root on Linux x86_64.

```sh
bash apps/gpui/linux/package-all.sh BIN_DIR OUT_DIR VERSION
```

Use the [prebuilt binaries](../README.md#build) from one checkout.
`BIN_DIR` must contain executable files named `skiff-gpui`, `skiffd`, `skiff`
and `skiff-host`. Use the `[package]` version from `apps/gpui/Cargo.toml`
without the `gpui-v` tag prefix. Use a new or empty output directory.
The script writes four files.

```text
skiff-gpui-X.Y.Z-linux-x86_64.tar.gz
skiff-gpui-X.Y.Z-linux-x86_64.deb
skiff-gpui-X.Y.Z-linux-x86_64.rpm
skiff-gpui-X.Y.Z-linux-x86_64.AppImage
```

## Runner

Use Bash, GNU coreutils, GNU findutils, awk, grep, sed, tar and gzip. On Ubuntu, provide
`dpkg-dev` (dpkg-deb with --root-owner-group), `rpm` (rpmbuild),
`desktop-file-utils`, `squashfs-tools` and `file`. Put the x86_64
`appimagetool` on PATH. Use a pinned tool and Type 2 runtime.
Set `APPIMAGE_RUNTIME_FILE` to the verified x86_64 runtime for offline runs.
Without it, appimagetool can download a runtime. The script sets
`APPIMAGE_EXTRACT_AND_RUN=1` for runners without FUSE.

The packages use the system libraries. Build on the oldest supported glibc
baseline. The client needs X11, XCB, xkbcommon and a Vulkan driver.

## Install layout

DEB and RPM use the package name `skiff-gpui`. They put two commands on
PATH: `/usr/bin/skiff-gpui` and `/usr/bin/skiff`, a link to
`/usr/lib/skiff-gpui/skiff`. The launcher finds all four binaries in
`/usr/lib/skiff-gpui`.

The packages own the `skiff` command. Skiff Classic, the package named
`skiff`, also installs `/usr/bin/skiff`. The DEB declares
`Conflicts: skiff` and `Replaces: skiff`. The RPM declares
`Obsoletes: skiff` and `Conflicts: skiff`. An install or upgrade of
`skiff-gpui` removes Classic, with its `skiffd`, `skiff-host` and
`skiff-desktop` in `/usr/bin`. Running daemons and sessions stay.

The tarball and the AppImage put no `skiff` on PATH. Use
**Help > Install skiff command…**. It links `~/.local/bin/skiff` to the
bundled CLI. For the AppImage, the link goes to the copy in `skiff-gpui/bin`
in the user data directory.

All four formats link the AppStream ID `com.solutionscay.skiff.gpui` to
`skiff-gpui.desktop` and the `skiff-gpui` icon. The packages claim no file
types or URLs. They leave Tauri user files and service settings alone.

AppRun and the tarball use the same launcher. It clears inherited
`APPIMAGE` and `SKIFF_HOST_BIN` to select the bundled Host. All four formats
[share the Tauri daemon by default](../README.md#installed-packages).
On cold start, the AppImage copies `skiffd` and its watcher CLI to
`skiff-gpui/bin` in the user data directory so they survive unmount.

For a local folder and tarball only, run
`apps/gpui/linux/package.sh target/release target/gpui-local`.
The output directory must be new. Keep the folder intact and put only
its `bin` directory on PATH.

## Linux updates

Packaging produces unsigned assets only. Keep GPUI drafts as prereleases.
Only explicit publication updates the [GPUI channel](https://github.com/solutionscay/skiff/releases/download/gpui-channel/latest-gpui.json).
A published GPUI release owns GitHub Latest and carries Classic's `latest.json`. See the [release guide](../../../docs/release.md).

Verify `latest-gpui.json.sig` (base64 Ed25519) against the exact manifest
bytes with the key embedded from [updater.pub](../updater.pub).
For a newer GPUI version, select
the matching `linux.x86_64` entry by format (`tar.gz`, `deb`, `rpm` or
`AppImage`). Check the download from its `url` against its `sha256`.

For DEB and RPM, automatic downloads stop at **Install update**. A click
stages the package in a sealed memory file and checks its hash and package
metadata. The system polkit agent authorizes one call to dpkg or rpm.
Canceling leaves Skiff open. **Show in folder** opens the download folder
for manual installation. After the package database confirms the new
version, **Restart Skiff** starts the updated client and closes the old one.

Replace the complete tarball folder or the original executable AppImage. The AppImage mount is
temporary. The client cannot use `APPIMAGE` to locate the original file.
Offer a download if the format or destination is unknown. Leave running
daemons and sessions alone.

## Verify staging without launching Skiff

Run from the repository root with prebuilt binaries, `desktop-file-utils`
and `appstream`.

```sh
(
set -eu
bins=target/release
tmp=$(mktemp -d)
trap 'rm -r -- "$tmp"' EXIT
stage=$(apps/gpui/linux/package.sh --stage-only "$bins" "$tmp/out")
for bin in skiff-gpui skiffd skiff skiff-host; do
    test -x "$stage/lib/skiff-gpui/$bin"
    cmp "$bins/$bin" "$stage/lib/skiff-gpui/$bin"
done
test -x "$stage/bin/skiff-gpui"
test "$(ls -A "$stage/bin")" = skiff-gpui
desktop-file-validate "$stage/share/applications/skiff-gpui.desktop"
appstreamcli validate-tree --no-net "$stage"
find "$stage" -type f -printf '%P\n' | sort
)
```
