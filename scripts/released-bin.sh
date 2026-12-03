#!/bin/sh
# Prints the folder of a released Skiff server build: skiff, skiffd and
# skiff-host of one version, for a test of an older version.
#
#   scripts/released-bin.sh [VERSION]        default: 2.3.3
#
# The build is downloaded one time from the GitHub release, checked against
# the release's SHA256SUMS, and kept in $SKIFF_RELEASED_CACHE (default
# ~/.cache/skiff-released). The script fails if `skiff --version` of the
# build is not VERSION, so a test never runs another version by mistake.
set -eu

version="${1:-2.3.3}"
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
dir="$cache/$name"
base="https://github.com/solutionscay/skiff/releases/download/v$version"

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

said="$("$dir/skiff" --version)"
if [ "$said" != "skiff $version" ]; then
  echo "released-bin: $dir/skiff says '$said', not 'skiff $version'" >&2
  exit 1
fi
echo "$dir"
