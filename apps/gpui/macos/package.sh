#!/bin/bash
# Run only in a trusted macOS release job. Both modes require Developer ID and notarization.
set +x
set -euo pipefail
umask 077
# Keep credentials out of child processes, including tools used for staging.
export -n APPLE_CERTIFICATE APPLE_CERTIFICATE_PASSWORD APPLE_SIGNING_IDENTITY \
    APPLE_ID APPLE_PASSWORD APPLE_TEAM_ID SPARKLE_PRIVATE_KEY
here=$(cd "$(dirname "$0")" && pwd)
source "$here/sparkle.sh"
[[ $# == 4 && ( $4 == test || $4 == draft ) ]] ||
    fail "usage: package.sh BIN_DIR OUT_DIR VERSION test|draft"
bins=$1 out=$2 version=$3 mode=$4
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "Expected X.Y.Z"
[[ $version == "$(sed -n 's/^version = "\(.*\)"$/\1/p' "$here/../Cargo.toml")" ]] ||
    fail "Version differs from the GPUI package"
[[ $(uname -s) == Darwin && $(uname -m) == arm64 ]] || fail "Run on Apple Silicon"
for name in APPLE_CERTIFICATE APPLE_CERTIFICATE_PASSWORD APPLE_SIGNING_IDENTITY \
            APPLE_ID APPLE_PASSWORD APPLE_TEAM_ID; do
    [[ -n ${!name:-} ]] || fail "Missing $name"
done
[[ $APPLE_SIGNING_IDENTITY == "Developer ID Application: "* ]] ||
    fail "Expected a Developer ID Application identity"
if [[ $mode == draft ]]; then
    require_sparkle
fi

programs=(skiff-gpui skiff skiffd skiff-host)
for bin in "${programs[@]}"; do
    [[ -f $bins/$bin && -x $bins/$bin ]] || fail "Missing $bin"
    [[ $(lipo -archs "$bins/$bin") == arm64 ]] || fail "Expected arm64 $bin"
done
stem=skiff-gpui-$version-macos-aarch64
mkdir -p "$out"
for asset in "$stem.dmg" "$stem.zip" appcast.xml; do
    [[ ! -e $out/$asset && ! -L $out/$asset ]] || fail "Output already exists"
done
work=$(mktemp -d)
keychain=$work/signing.keychain-db
stage="fetch Sparkle"
cleanup() {
    local status=$?
    if (( status != 0 )); then
        printf 'Skiff GPUI: %s failed (exit %d)\n' "$stage" "$status" >&2
    fi
    if [[ -f $keychain ]]; then
        security delete-keychain "$keychain" >/dev/null 2>&1 || true
    fi
    rm -rf "$work"
}
trap cleanup EXIT
fetch_sparkle

# Never write the certificate or keychain into the artifact directory.
import_identity() {
    local password
    password=$(openssl rand -hex 32) || return 1
    printf '%s' "$APPLE_CERTIFICATE" | base64 -D > "$work/identity.p12" || return 1
    security create-keychain -p "$password" "$keychain" || return 1
    security unlock-keychain -p "$password" "$keychain" || return 1
    security import "$work/identity.p12" -k "$keychain" -P "$APPLE_CERTIFICATE_PASSWORD" \
        -T /usr/bin/codesign || return 1
    security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$password" "$keychain"
}
stage="import Developer ID"
import_identity >/dev/null 2>&1 || fail "Developer ID import failed"
unset APPLE_CERTIFICATE APPLE_CERTIFICATE_PASSWORD
sign() {
    local diagnostic status reason
    stage="sign $1"
    shift
    # Tool output can contain the identity. Report only fixed categories.
    diagnostic=$(codesign --force --timestamp --options runtime --keychain "$keychain" \
        --sign "$APPLE_SIGNING_IDENTITY" "$@" 2>&1) || {
        status=$?
        case "$diagnostic" in
            *"no identity found"*|*"could not be found in the keychain"*) reason="identity lookup" ;;
            *"unable to build chain"*) reason="certificate chain" ;;
            *"User interaction is not allowed"*) reason="keychain interaction" ;;
            *errSecInternalComponent*) reason="errSecInternalComponent" ;;
            *"timestamp service"*) reason="timestamp service" ;;
            *) reason="codesign" ;;
        esac
        stage="$stage ($reason)"
        exit "$status"
    }
}
notarize() {
    xcrun notarytool submit "$1" --apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" \
        --team-id "$APPLE_TEAM_ID" --wait --output-format json > "$work/status.json" 2>/dev/null ||
        fail "Notary submission failed"
    [[ $(plutil -extract status raw "$work/status.json" 2>/dev/null) == Accepted ]] ||
        fail "Apple did not accept the submission"
    xcrun stapler staple "$2"
    xcrun stapler validate "$2"
}

# Standard read and execute permissions inside the shipped bundle.
umask 022
stage="stage app bundle"
app="$work/disk/Skiff GPUI.app"
contents=$app/Contents
framework=$contents/Frameworks/Sparkle.framework
mkdir -p "$contents"/{MacOS,Frameworks,Resources}
python3 "$here/metadata.py" info "$version" "$mode" > "$contents/Info.plist"
plutil -lint "$contents/Info.plist"
install -m644 "$here/../../desktop/src-tauri/icons/icon.icns" "$contents/Resources/"
for bin in "${programs[@]}"; do
    install -m755 "$bins/$bin" "$contents/MacOS/$bin"
done
for bin in skiff skiffd skiff-host; do
    sign "$bin" "$contents/MacOS/$bin"
done
stage="copy Sparkle"
ditto "$work/sdk/Sparkle.framework" "$framework"
current=$framework/Versions/Current
for nested in XPCServices/Downloader.xpc XPCServices/Installer.xpc Autoupdate Updater.app; do
    sign "$nested" --preserve-metadata=entitlements "$current/$nested"
done
sign Sparkle.framework "$framework"
sign app "$app"
stage="verify app signature"
codesign --verify --deep --strict "$app" >/dev/null 2>&1
codesign -dv --verbose=4 "$app" 2>&1 | grep -Fx "TeamIdentifier=$APPLE_TEAM_ID" >/dev/null ||
    fail "Unexpected signing team"

# Submit the app first. Both distribution formats must carry its stapled ticket.
stage="archive app for notarization"
ditto -c -k --keepParent "$app" "$work/submit.zip"
stage="notarize app"
notarize "$work/submit.zip" "$app"
stage="assess app"
spctl --assess --type execute "$app" >/dev/null 2>&1 || fail "Gatekeeper rejected the app"
zip=$work/$stem.zip
dmg=$work/$stem.dmg
stage="create ZIP"
ditto -c -k --keepParent "$app" "$zip"
if [[ $mode == draft ]]; then
    stage="sign ZIP and write appcast"
    signature=$(sign_file "$zip")
    python3 "$here/metadata.py" appcast "$version" "$zip" "$signature" > "$work/appcast.xml"
fi

stage="create disk image"
ln -s /Applications "$work/disk/Applications"
hdiutil create -quiet -volname 'Skiff GPUI' -srcfolder "$work/disk" -format UDZO "$dmg"
sign DMG "$dmg"
stage="notarize disk image"
notarize "$dmg" "$dmg"
stage="verify disk image signature"
codesign --verify --strict "$dmg" >/dev/null 2>&1
stage="assess disk image"
spctl --assess --type open --context context:primary-signature "$dmg" >/dev/null 2>&1 ||
    fail "Gatekeeper rejected the disk image"
stage="export artifacts"
mv "$zip" "$dmg" "$out/"
if [[ $mode == draft ]]; then
    mv "$work/appcast.xml" "$out/"
fi
