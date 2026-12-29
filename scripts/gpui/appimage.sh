#!/usr/bin/env bash
# Fetch both inputs explicitly so appimagetool never selects its own runtime.
set -euo pipefail

download_asset() {
    local project=$1 name=$2 file=$3 digest
    digest=$(curl -fsSL --retry 3 "https://api.github.com/repos/AppImage/$project/releases/tags/continuous" |
        jq -er --arg name "$name" '.assets[] | select(.name == $name) | .digest')
    [[ "$digest" =~ ^sha256:[0-9a-f]{64}$ ]]
    curl -fsSL --retry 3 "https://github.com/AppImage/$project/releases/download/continuous/$name" -o "$file"
    printf '%s  %s\n' "${digest#sha256:}" "$file" | sha256sum --check
}

tools=$(mktemp -d)
download_asset appimagetool appimagetool-x86_64.AppImage "$tools/appimagetool"
download_asset type2-runtime runtime-x86_64 "$tools/runtime"
chmod +x "$tools/appimagetool"
echo "$tools" >> "$GITHUB_PATH"
echo "APPIMAGE_RUNTIME_FILE=$tools/runtime" >> "$GITHUB_ENV"
