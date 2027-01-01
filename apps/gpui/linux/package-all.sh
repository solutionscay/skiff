#!/usr/bin/env bash
# Package prebuilt native binaries. Keep intermediate files out of the asset set.
set -euo pipefail
umask 022
if [[ $# != 3 || ! $3 =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo "usage: $0 BIN_DIR OUT_DIR X.Y.Z" >&2
    exit 2
fi
bins=$1
out=$2
version=$3
here=$(cd -- "$(dirname -- "$0")" && pwd)
name=skiff-gpui-$version-linux-x86_64
if [[ $(uname -sm) != "Linux x86_64" ]]; then
    echo "GPUI release packages require Linux x86_64" >&2
    exit 1
fi
mkdir -p -- "$out"
out=$(realpath -- "$out")
if [[ -n $(ls -A -- "$out") ]]; then
    echo "Output directory must be empty: $out" >&2
    exit 1
fi
work=$(mktemp -d "$out/.package.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
stage=$("$here/package.sh" --stage-only "$bins" "$work/tree")
if [[ ${stage##*/} != "$name" ]]; then
    echo "Version $version does not match apps/gpui/Cargo.toml" >&2
    exit 1
fi
asset=$work/$name
tar -czf "$asset.tar.gz" -C "$work/tree" "$name"

# Both system packages install the same prefix. Keep the license out of /usr/LICENSE.
mkdir -p "$work/deb/DEBIAN"
export SKIFF_PREFIX="$work/deb/usr"
mv "$stage" "$SKIFF_PREFIX"
mkdir -p "$SKIFF_PREFIX/share/doc/skiff-gpui"
mv "$SKIFF_PREFIX/LICENSE" "$SKIFF_PREFIX/share/doc/skiff-gpui/copyright"
# The system packages own the skiff command. Classic, the package named skiff, goes.
# Keep the target absolute: Help accepts only a link to the bundled CLI.
ln -s /usr/lib/skiff-gpui/skiff "$SKIFF_PREFIX/bin/skiff"
# Debian counts each directory as 1 KiB and rounds each file up separately.
installed_size=$(find "$SKIFF_PREFIX" -type d -printf '1\n' -o -printf '%s\n' |
    awk '{ total += int(($1 + 1023) / 1024) } END { print total }')
cat > "$work/deb/DEBIAN/control" <<CONTROL
Package: skiff-gpui
Version: $version
Architecture: amd64
Maintainer: Solutions Cay LLC <support@solutionscay.com>
Homepage: https://skiff.solutionscay.com/
Installed-Size: $installed_size
Section: devel
Priority: optional
Depends: libc6, libgcc-s1, libxcb1, libxkbcommon0, libxkbcommon-x11-0, libvulkan1
Conflicts: skiff
Replaces: skiff
Description: Manage coding agents and shell sessions across projects
 Skiff organizes terminal sessions by project and Git worktree.
 Run coding agents and shells side by side in one window.
 .
 The Skiff daemon keeps sessions running when you close the window.
 Open Skiff again to reconnect.
CONTROL
dpkg-deb --root-owner-group --build "$work/deb" "$asset.deb"

mkdir -p "$work/rpm"/{BUILD,BUILDROOT,RPMS,SOURCES,SPECS,SRPMS}
rpmbuild -bb --define "_topdir $work/rpm" --define "gpui_version $version" \
    --define "_rpmfilename $name.rpm" "$here/skiff-gpui.spec"
mv "$work/rpm/RPMS/$name.rpm" "$asset.rpm"

app=$work/Skiff.AppDir
mkdir "$app"
# The AppImage cannot own /usr/bin. Help links the command on request.
rm -- "$SKIFF_PREFIX/bin/skiff"
mv "$SKIFF_PREFIX" "$app/usr"
ln -s usr/bin/skiff-gpui "$app/AppRun"
# An integrated AppImage can run without a launcher on the host PATH.
sed -i '/^TryExec=/d' "$app/usr/share/applications/skiff-gpui.desktop"
ln -s usr/share/applications/skiff-gpui.desktop "$app/skiff-gpui.desktop"
ln -s usr/share/icons/hicolor/256x256/apps/skiff-gpui.png "$app/skiff-gpui.png"
ln -s skiff-gpui.png "$app/.DirIcon"
args=()
if [[ -n ${APPIMAGE_RUNTIME_FILE:-} ]]; then
    args+=(--runtime-file "$APPIMAGE_RUNTIME_FILE")
fi
ARCH=x86_64 VERSION=$version APPIMAGE_EXTRACT_AND_RUN=1 \
    appimagetool "${args[@]}" "$app" "$asset.AppImage"
chmod 755 "$asset.AppImage"
mv -- "$asset".{tar.gz,deb,rpm,AppImage} "$out/"
