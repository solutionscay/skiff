#!/bin/bash
set +x
set -euo pipefail
umask 077
here=$(cd "$(dirname "$0")" && pwd)
source "$here/sparkle.sh"
[[ $# == 1 && -s $1 && -f $1 ]] || fail "usage: sign-manifest.sh FILE"
[[ $(uname -s) == Darwin ]] || fail "Run on macOS"
require_sparkle
file=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fetch_sparkle
sign_file "$file" > "$work/manifest.sig"
mv -f "$work/manifest.sig" "$file.sig"
