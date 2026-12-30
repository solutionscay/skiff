# Sourced by the release entry points with tracing off and a private work directory.
fail() {
    echo "Skiff GPUI: $1" >&2
    exit 1
}

require_sparkle() {
    [[ -n ${SPARKLE_PRIVATE_KEY:-} ]] || fail "Missing Sparkle private key"
    export -n SPARKLE_PRIVATE_KEY
    local key
    key=$(python3 "$here/../../../scripts/gpui/updater_key.py") || fail "Invalid updater key"
    readonly updater_key="$key"
}

fetch_sparkle() {
    local version=2.8.1
    local archive="Sparkle-$version.tar.xz"
    # Update with the asset digest at https://github.com/sparkle-project/Sparkle/releases/expanded_assets/2.8.1
    local digest=5cddb7695674ef7704268f38eccaee80e3accbf19e61c1689efff5b6116d85be
    curl -q --fail --silent --show-error --location --proto '=https' --retry 3 \
        "https://github.com/sparkle-project/Sparkle/releases/download/$version/$archive" \
        -o "$work/$archive" || fail "Sparkle archive download failed"
    (cd "$work" && printf '%s  %s\n' "$digest" "$archive" | shasum -a 256 -c -) ||
        fail "Sparkle archive SHA-256 verification failed"
    mkdir "$work/sdk"
    (umask 022 && tar -xf "$work/$archive" -C "$work/sdk")
    [[ -x "$work/sdk/bin/sign_update" ]] || fail "Missing Sparkle signer"
}

# Only accept a raw Ed25519 signature that verifies with the key shipped to clients.
sign_file() {
    local signature
    signature=$(printf '%s' "$SPARKLE_PRIVATE_KEY" |
        "$work/sdk/bin/sign_update" --ed-key-file - -p "$1" 2>/dev/null) ||
        fail "Sparkle signing failed"
    [[ $signature =~ ^[A-Za-z0-9+/]{86}==$ ]] || fail "Invalid Sparkle signature"
    xcrun swift "$here/verify.swift" "$1" "$signature" "$updater_key" >/dev/null 2>&1 ||
        fail "Sparkle signature does not verify"
    printf '%s' "$signature"
}
