#!/bin/bash
# Run from a clean checkout on the Apple Silicon release host.
set +x
set -euo pipefail
unset APPLE_CERTIFICATE APPLE_CERTIFICATE_PASSWORD APPLE_ID APPLE_PASSWORD \
    SPARKLE_PRIVATE_KEY SKIFF_SERVER_SIGNING_KEY SKIFF_SERVER_LEGACY CARGO \
    SKIFF_SOCKET SKIFF_SESSION SKIFF_SHELL XDG_RUNTIME_DIR
# SSH does not load the interactive shell's Homebrew or rustup setup.
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:$HOME/.local/bin:$PATH"
export CARGO_BUILD_JOBS=8 RUSTUP_TOOLCHAIN=1.101.0 PYTHONDONTWRITEBYTECODE=1
export GIT_OPTIONAL_LOCKS=0 RUSTUP_AUTO_INSTALL=0

die() { echo "macos.sh: $*" >&2; exit 1; }
[[ $# == 4 ]] || die "usage: macos.sh check|build server|gpui|both OUT SHA"
action=$1 component=$2 out=$3 sha=$4
case $action in check|build) ;; *) die "Expected check or build" ;; esac
case $component in server|gpui|both) ;; *) die "Expected server, gpui or both" ;; esac
[[ $out == /* && $sha =~ ^[0-9a-f]{40}$ ]] || die "Expected absolute OUT and full commit SHA"
[[ $(uname -s) == Darwin && $(uname -m) == arm64 ]] || die "Run on Apple Silicon"
check_source() {
    [[ $(git rev-parse HEAD) == "$sha" ]] || die "HEAD differs from requested SHA"
    local changes
    changes=$(git status --porcelain --untracked-files=all)
    [[ -z $changes ]] || die "Expected a clean release checkout"
}

require_tools() {
    local tool
    for tool in "$@"; do
        command -v "$tool" >/dev/null || die "Missing $tool"
    done
}

# The driver streams check over SSH before the checkout exists.
require_tools git rustup cargo rustc python3 xcrun lipo tar shasum
xcrun --find clang >/dev/null
xcrun --sdk macosx --show-sdk-path >/dev/null
rustup toolchain list | grep -E '^1\.101\.0-aarch64-apple-darwin( |$)' >/dev/null ||
    die "Missing native Rust 1.101.0"
rustc -vV | grep -Fx 'host: aarch64-apple-darwin' >/dev/null || die "Expected native rustc"
rustc --version | grep -E '^rustc 1\.101\.0 ' >/dev/null || die "Expected Rust 1.101.0"
cargo --version | grep -E '^cargo 1\.101\.0 ' >/dev/null || die "Expected Cargo 1.101.0"
if [[ $component != gpui ]]; then
    targets=$(rustup target list --installed)
    for arch in aarch64 x86_64; do
        grep -Fx "$arch-apple-darwin" <<< "$targets" >/dev/null || die "Missing Rust target $arch-apple-darwin"
    done
fi

if [[ $component != server ]]; then
    require_tools codesign
    python3 -c 'import sys; sys.exit(sys.version_info < (3, 9))' || die "Expected Python 3.9 or newer"
    xcrun -sdk macosx metal --version >/dev/null || die "Missing working Metal compiler"
    xcrun -sdk macosx metallib --version >/dev/null || die "Missing working metallib"
fi

[[ ! -e $out || ( -d $out && -w $out ) ]] || die "Expected a writable output directory"
if [[ $action == check ]]; then
    echo "macOS prerequisites passed for $component"
    exit 0
fi

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
check_source
source "$root/scripts/server-bundle/version.sh"
[[ -f Cargo.lock ]] || die "Missing Cargo.lock"

assets=()
if [[ $component != gpui ]]; then
    for arch in aarch64 x86_64; do
        assets+=("skiff-server-$server_version-macos-$arch.tar.gz")
    done
fi
if [[ $component != server ]]; then
    [[ -f apps/gpui/Cargo.lock ]] || die "Missing GPUI lockfile"
    gpui_version=$(read_version apps/gpui/Cargo.toml package)
    [[ -n $gpui_version ]] || die "Missing GPUI version"
    stem=skiff-gpui-$gpui_version-macos-aarch64
    assets+=("$stem.unsigned.tar")
fi
for asset in "${assets[@]}"; do
    [[ ! -e $out/$asset && ! -L $out/$asset ]] || die "Output already exists: $asset"
done

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export RUNNER_TEMP="$work"
umask 022
stage=$work/assets
mkdir "$stage"

build_server() {
    local bin arch=$1 name=skiff-server-$server_version-macos-$1 mach=$1
    [[ $arch != aarch64 ]] || mach=arm64
    COPYFILE_DISABLE=1 sh scripts/server-bundle/build.sh "$arch-apple-darwin" macos "$arch" "$stage"
    tar -xzf "$stage/$name.tar.gz" -C "$work"
    for bin in skiffd skiff-host skiff; do
        [[ $(lipo -archs "$work/$name/$bin") == "$mach" ]] || die "Wrong architecture for $bin"
    done
    python3 - "$work/$name" "$server_version" "$arch" "$(git rev-parse --short=12 HEAD)" <<'PY'
import hashlib
import json
from pathlib import Path
import sys

folder, version, arch, commit = sys.argv[1:]
root = Path(folder)
manifest = json.loads((root / "manifest.json").read_bytes())
expected = dict(name="skiff-server", version=version, server_version=version,
                os="macos", arch=arch, target=arch + "-apple-darwin",
                commit=commit, build=commit)
if any(manifest.get(k) != v for k, v in expected.items()) or not manifest.get("protocol"):
    sys.exit("Unexpected server manifest")
files = ("skiffd", "skiff-host", "skiff", "install.sh")
if manifest["files"] != {f: hashlib.sha256((root / f).read_bytes()).hexdigest() for f in files}:
    sys.exit("Server file digest mismatch")
PY
}

build_gpui() {
    local bin
    bash scripts/gpui/build.sh aarch64-apple-darwin
    check_source
    mkdir "$work/bin"
    for bin in skiff-gpui skiff skiffd skiff-host; do
        [[ $(lipo -archs "target/release/$bin") == arm64 ]] || die "Expected arm64 $bin"
        install -m755 "target/release/$bin" "$work/bin/$bin"
        # Remove the linker's ad hoc signature on the disposable copy only.
        if codesign -d "$work/bin/$bin" >/dev/null 2>&1; then
            codesign --remove-signature "$work/bin/$bin"
        fi
    done
    python3 scripts/local-release/mac_inputs.py "$work/bin" "$stage/$stem.unsigned.tar"
}

if [[ $component != gpui ]]; then
    build_server aarch64
    build_server x86_64
fi
if [[ $component != server ]]; then
    build_gpui
fi
check_source
for asset in "${assets[@]}"; do
    [[ -s $stage/$asset ]] || die "Missing $asset"
done
mkdir -p "$out"
for asset in "${assets[@]}"; do
    mv -n "$stage/$asset" "$out/$asset"
    [[ ! -e $stage/$asset ]] || die "Cannot export $asset"
done
