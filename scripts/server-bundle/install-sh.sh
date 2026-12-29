#!/bin/sh
# Writes <dir>/install.sh, the one-command install for a server with only a
# shell: the app's own server script (crates/skiff-client/src/host/server.sh)
# with this release's version, the SHA-256 of each bundle (from
# <dir>/SHA256SUMS) and the public key of their signatures written in.
#
#   install-sh.sh <dir>
set -eu
dir=$1
root=$(cd "$(dirname "$0")/../.." && pwd)
. "$root/scripts/server-bundle/version.sh"
pubkey=$(sed -n 2p "$root/crates/skiff-client/src/host/server-bundle.pub")
[ -s "$dir/SHA256SUMS" ] || { echo "install-sh.sh: no SHA256SUMS in $dir" >&2; exit 1; }
# Only exact asset names from this release can enter the shell template.
if ! awk -v v="$version" '
  BEGIN {
    for (i = 1; i <= 4; i++) {
      os = i <= 2 ? "linux" : "macos"
      arch = i % 2 ? "x86_64" : "aarch64"
      allowed["skiff-server-" v "-" os "-" arch ".tar.gz"] = 1
    }
  }
  length($1) != 64 || $1 !~ /^[0-9a-f]+$/ || $0 != $1 "  " $2 || !allowed[$2] || seen[$2]++ { exit 1 }
' "$dir/SHA256SUMS"; then
  echo "install-sh.sh: invalid or duplicate SHA256SUMS entry for $tag" >&2; exit 1
fi
awk -v v="$version" -v tag="$tag" -v server="$server_version" -v k="$pubkey" -v sums="$dir/SHA256SUMS" '
  $0 == "release='"''"'" { print "release=\047" v "\047"; next }
  $0 == "release_tag='"''"'" { print "release_tag=\047" tag "\047"; next }
  $0 == "server_release='"''"'" { print "server_release=\047" server "\047"; next }
  $0 == "pubkey='"''"'" { print "pubkey=\047" k "\047"; next }
  $0 == "sums='"''"'" { printf "sums=\047"; while ((getline l < sums) > 0) print l; print "\047"; next }
  { print }
' "$root/crates/skiff-client/src/host/server.sh" > "$dir/install.sh"
grep -Fqx "release='$version'" "$dir/install.sh" || { echo "install-sh.sh: the release line is missing" >&2; exit 1; }
echo "$dir/install.sh"
