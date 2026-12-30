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
    require_tools security codesign spctl plutil ditto hdiutil curl
    for tool in swift notarytool stapler; do
        xcrun --find "$tool" >/dev/null || die "Missing Xcode tool $tool"
    done
    python3 -c 'import sys; sys.exit(sys.version_info < (3, 9))' || die "Expected Python 3.9 or newer"

    # Xcode can find a launcher even when the Metal compiler is missing.
    ready=true
    if ! xcrun -sdk macosx metal --version >/dev/null 2>&1 ||
       ! xcrun -sdk macosx metallib --version >/dev/null 2>&1; then
        echo "Missing working Metal compiler or metallib" >&2
        ready=false
    fi

    # Select a unique valid identity. Keep all certificate details on the Mac.
    identity=$(security find-identity -v -p codesigning | awk -F '"' '
        $2 ~ /^Developer ID Application: / &&
        (!length(ENVIRON["APPLE_SIGNING_IDENTITY"]) || $2 == ENVIRON["APPLE_SIGNING_IDENTITY"]) {
            split($1, fields, " "); print fields[2], $2
        }')
    pattern='^([[:xdigit:]]{40}) Developer ID Application: .+ \(([A-Z0-9]{10})\)$'
    if [[ $identity != *$'\n'* && $identity =~ $pattern ]]; then
        fingerprint=${BASH_REMATCH[1]}
        team=${BASH_REMATCH[2]}
    else
        echo "Set APPLE_SIGNING_IDENTITY to one valid Developer ID Application name" >&2
        ready=false
    fi

    # Metadata only. Do not unlock the keychain or invoke an authenticated
    # notarytool command during an SSH prerequisite check.
    if ! python3 - <<'PYTHON'
import ctypes as c
import sys

security = c.CDLL("/System/Library/Frameworks/Security.framework/Security")
keychain = c.c_void_p()
status = c.c_uint32()
if (security.SecKeychainSetUserInteractionAllowed(False)
        or security.SecKeychainCopyDefault(c.byref(keychain))
        or security.SecKeychainGetStatus(keychain, c.byref(status))
        or not status.value & 1):  # kSecUnlockStateStatus
    sys.exit("Default Keychain locked or unavailable in this session")
PYTHON
    then
        ready=false
    fi
    if [[ -z ${APPLE_NOTARY_PROFILE:-} ]]; then
        echo "Missing APPLE_NOTARY_PROFILE in the Mac environment" >&2
        ready=false
    fi
    sparkle_account=skiff-gpui
    if ! security find-generic-password -s https://sparkle-project.org -a "$sparkle_account" >/dev/null 2>&1; then
        echo "Missing Sparkle Keychain account $sparkle_account" >&2
        ready=false
    fi
    $ready || die "GPUI prerequisites incomplete"
fi

[[ ! -e $out || ( -d $out && -w $out ) ]] || die "Expected a writable output directory"
if [[ $action == check ]]; then
    echo "macOS prerequisites passed for $component"
    exit 0
fi

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
here=$root/apps/gpui/macos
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
    xcrun notarytool history --keychain-profile "$APPLE_NOTARY_PROFILE" >/dev/null 2>&1 ||
        die "Cannot read notarization history with the configured profile"
    source "$here/sparkle.sh"
    [[ -f apps/gpui/Cargo.lock ]] || die "Missing GPUI lockfile"
    gpui_version=$(read_version apps/gpui/Cargo.toml package)
    [[ -n $gpui_version ]] || die "Missing GPUI version"
    updater_key=$(python3 scripts/gpui/updater_key.py)
    stem=skiff-gpui-$gpui_version-macos-aarch64
    assets+=("$stem.dmg" "$stem.zip" "$stem.zip.sig")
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
    sh scripts/server-bundle/build.sh "$arch-apple-darwin" macos "$arch" "$stage"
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

sign() {
    codesign --force --timestamp --options runtime --sign "$fingerprint" "$@" >/dev/null 2>&1 ||
        die "Developer ID signing failed for ${!#}"
}

notarize() {
    xcrun notarytool submit "$1" --keychain-profile "$APPLE_NOTARY_PROFILE" \
        --wait --output-format json > "$work/status.json" 2>/dev/null ||
        die "Notary submission failed"
    [[ $(plutil -extract status raw "$work/status.json") == Accepted ]] ||
        die "Apple did not accept the submission"
    xcrun stapler staple "$2"
    xcrun stapler validate "$2"
}

verify_app() {
    codesign --verify --deep --strict "$1"
    codesign -dv --verbose=4 "$1" 2>&1 | grep -Fx "TeamIdentifier=$team" >/dev/null ||
        die "Unexpected signing team"
    spctl --assess --type execute "$1"
}

build_gpui() {
    local app="$work/disk/Skiff GPUI.app" zip=$stage/$stem.zip dmg=$stage/$stem.dmg
    local contents=$app/Contents bin nested
    local framework=$contents/Frameworks/Sparkle.framework
    bash scripts/gpui/build.sh aarch64-apple-darwin
    check_source
    fetch_sparkle
    mkdir -p "$contents"/{MacOS,Frameworks,Resources}
    python3 "$here/metadata.py" info "$gpui_version" draft > "$contents/Info.plist"
    plutil -lint "$contents/Info.plist"
    install -m644 apps/desktop/src-tauri/icons/icon.icns "$contents/Resources/"
    for bin in skiff-gpui skiff skiffd skiff-host; do
        [[ $(lipo -archs "target/release/$bin") == arm64 ]] || die "Expected arm64 $bin"
        install -m755 "target/release/$bin" "$contents/MacOS/$bin"
    done
    for bin in skiff skiffd skiff-host; do
        sign "$contents/MacOS/$bin"
    done
    ditto "$work/sdk/Sparkle.framework" "$framework"
    for nested in XPCServices/Downloader.xpc XPCServices/Installer.xpc Autoupdate Updater.app; do
        sign --preserve-metadata=entitlements "$framework/Versions/Current/$nested"
    done
    sign "$framework"
    sign "$app"
    codesign --verify --deep --strict "$app"
    ditto -c -k --keepParent "$app" "$work/submit.zip"
    notarize "$work/submit.zip" "$app"
    verify_app "$app"

    ditto -c -k --keepParent "$app" "$zip"
    ditto -x -k "$zip" "$work/extracted"
    xcrun stapler validate "$work/extracted/Skiff GPUI.app"
    verify_app "$work/extracted/Skiff GPUI.app"
    # Let Sparkle access its native Keychain entry directly.
    local signature
    signature=$("$work/sdk/bin/sign_update" --account "$sparkle_account" -p "$zip" 2>/dev/null) ||
        die "Sparkle signing failed"
    [[ $signature =~ ^[A-Za-z0-9+/]{86}==$ ]] || die "Invalid Sparkle signature"
    xcrun swift "$here/verify.swift" "$zip" "$signature" "$updater_key" >/dev/null 2>&1 ||
        die "Sparkle signature does not verify"
    printf '%s' "$signature" > "$zip.sig"

    ln -s /Applications "$work/disk/Applications"
    hdiutil create -quiet -volname Skiff -srcfolder "$work/disk" -format UDZO "$dmg"
    sign "$dmg"
    notarize "$dmg" "$dmg"
    codesign --verify --strict "$dmg"
    spctl --assess --type open --context context:primary-signature "$dmg"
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
