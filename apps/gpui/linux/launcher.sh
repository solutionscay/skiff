#!/bin/sh
set -eu
launcher=$(readlink -f -- "$0")
lib=$(dirname -- "$launcher")/../lib/skiff-gpui
# Use the sibling Host. An inherited APPIMAGE triggers a copy to shared storage.
unset APPIMAGE SKIFF_HOST_BIN
for bin in skiffd skiff skiff-host; do
    if [ ! -f "$lib/$bin" ] || [ ! -x "$lib/$bin" ]; then
        echo "Missing executable: $lib/$bin" >&2
        exit 1
    fi
done
exec "$lib/skiff-gpui" "$@"
