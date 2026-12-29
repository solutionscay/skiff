#!/bin/sh
# Stage prebuilt native Linux binaries. The output directory must be new.
set -eu
archive=yes
if [ "${1:-}" = --stage-only ]; then
    archive=no
    shift
fi
if [ "$#" -ne 2 ]; then
    echo "usage: $0 [--stage-only] BIN_DIR NEW_OUTPUT_DIR" >&2
    exit 2
fi
bins=$1 out=$2
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
root=$here/../../..
icons=$root/apps/desktop/src-tauri/icons
version=$(awk -F '"' '
    /^\[/ { package_section = ($0 == "[package]") }
    package_section && /^version[[:space:]]*=/ { print $2; exit }
' "$here/../Cargo.toml")
if ! printf '%s\n' "$version" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$'; then
    echo "Expected X.Y.Z in apps/gpui/Cargo.toml [package]" >&2
    exit 1
fi
name=skiff-gpui-$version-linux-$(uname -m)
stage=$out/$name
lib=$stage/lib/skiff-gpui
share=$stage/share
programs="skiff-gpui skiffd skiff skiff-host"
for bin in $programs; do
    if [ ! -f "$bins/$bin" ] || [ ! -x "$bins/$bin" ]; then
        echo "Missing executable: $bins/$bin" >&2
        exit 1
    fi
done

# Never merge a package into an existing prefix.
mkdir -- "$out"
mkdir -p -- "$stage/bin" "$lib" "$share/applications"
for bin in $programs; do
    install -m755 -- "$bins/$bin" "$lib/$bin"
done
install -m755 -- "$here/launcher.sh" "$stage/bin/skiff-gpui"
install -m644 -- "$here/skiff-gpui.desktop" "$share/applications/"
metadata=com.solutionscay.skiff.gpui.metainfo.xml
install -Dm644 -- "$here/$metadata" "$share/metainfo/$metadata"
install -m644 -- "$root/LICENSE" "$stage/LICENSE"
for size in 32 128 256; do
    png=${size}x${size}.png
    if [ "$size" = 256 ]; then png=128x128@2x.png; fi
    install -Dm644 -- "$icons/$png" "$share/icons/hicolor/${size}x${size}/apps/skiff-gpui.png"
done
if [ "$archive" = yes ]; then
    tar -czf "$out/$name.tar.gz" -C "$out" "$name"
fi
printf '%s\n' "$stage"
