#!/bin/sh
# Get a historical server for compatibility tests. Bare versions retain
# the legacy vX.Y.Z meaning. Never guess a channel or fall back to latest.
#   scripts/released-bin.sh [--dry-run] [server-vX.Y.Z|vX.Y.Z|X.Y.Z]
set -eu

dry_run=false
if [ "${1-}" = --dry-run ]; then
  dry_run=true
  shift
fi
tag=${1-2.3.3}
case "$tag" in
  server-v*) version=${tag#server-v} ;;
  v*) version=${tag#v} ;;
  *) version=$tag; tag="v$version" ;;
esac
case "$version" in
  *[!0-9.]*) version='' ;;
esac
if [ "$#" -gt 1 ] || ! printf '%s\n' "$version" | grep -Eq '^(0|[1-9][0-9]*)(\.(0|[1-9][0-9]*)){2}$'; then
  echo "usage: $0 [--dry-run] [server-vX.Y.Z|vX.Y.Z|X.Y.Z]" >&2
  exit 2
fi
cache="${SKIFF_RELEASED_CACHE:-$HOME/.cache/skiff-released}"

case "$(uname -s)" in
  Darwin) os=macos ;;
  Linux) os=linux ;;
  *) echo "released-bin: no released build for $(uname -s)" >&2; exit 1 ;;
esac
case "$(uname -m)" in
  arm64 | aarch64) arch=aarch64 ;;
  x86_64 | amd64) arch=x86_64 ;;
  *) echo "released-bin: no released build for $(uname -m)" >&2; exit 1 ;;
esac

name="skiff-server-$version-$os-$arch"
# The two tag families can have identical version numbers.
case "$tag" in
  server-v*) cache="$cache/server" ;;
esac
dir="$cache/$name"
base="https://github.com/solutionscay/skiff/releases/download/$tag"
if [ "$dry_run" = true ]; then
  echo "$base/$name.tar.gz"
  exit 0
fi

if [ ! -x "$dir/skiffd" ]; then
  mkdir -p "$cache"
  tmp="$(mktemp -d "$cache/.get.XXXXXX")"
  trap 'rm -rf "$tmp"' EXIT
  curl -fsSL -o "$tmp/$name.tar.gz" "$base/$name.tar.gz"
  curl -fsSL -o "$tmp/SHA256SUMS" "$base/SHA256SUMS"
  want="$(awk -v f="$name.tar.gz" '$2 == f || $2 == "*" f { print $1 }' "$tmp/SHA256SUMS")"
  if command -v sha256sum >/dev/null 2>&1; then
    got="$(sha256sum "$tmp/$name.tar.gz" | awk '{ print $1 }')"
  else
    got="$(shasum -a 256 "$tmp/$name.tar.gz" | awk '{ print $1 }')"
  fi
  if [ -z "$want" ] || [ "$want" != "$got" ]; then
    echo "released-bin: the checksum of $name.tar.gz is wrong" >&2
    exit 1
  fi
  tar -xzf "$tmp/$name.tar.gz" -C "$tmp"
  rm -rf "$dir"
  mv "$tmp/$name" "$dir"
fi

check_version() {
  said=$("$dir/$1" --version)
  if [ "$said" != "$1 $version" ]; then
    echo "released-bin: $dir/$1 says '$said', expected '$1 $version'" >&2
    exit 1
  fi
}

case "$tag" in
  server-v*)
    check_version skiffd
    check_version skiff-host
    ;;
  v*) check_version skiff ;;
esac
echo "$dir"
