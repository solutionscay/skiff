#!/usr/bin/env bash
# Build unsigned assets with the checkout's existing Cargo cache.
set +x
set -euo pipefail
export LC_ALL=C CARGO_BUILD_JOBS=8 GIT_OPTIONAL_LOCKS=0
unset SKIFF_SERVER_LEGACY SKIFF_SOCKET SKIFF_SESSION SKIFF_SHELL XDG_RUNTIME_DIR \
    SKIFF_SERVER_SIGNING_KEY SPARKLE_PRIVATE_KEY GH_TOKEN GITHUB_TOKEN CARGO

die() { echo "linux.sh: $*" >&2; exit 1; }
[[ $# == 4 ]] || die "usage: linux.sh check|build server|gpui|both OUT SHA"
action=$1 component=$2 out=$3 sha=$4
[[ $action =~ ^(check|build)$ ]] || die "Expected check or build"
[[ $component =~ ^(server|gpui|both)$ ]] || die "Expected server, gpui or both"
[[ $out == /* && $sha =~ ^[0-9a-f]{40}$ ]] || die "Expected absolute OUT and full SHA"
[[ $(uname -sm) == "Linux x86_64" ]] || die "Run on Linux x86_64"
cd -- "$(dirname -- "$0")/../.."
root=$PWD

check_source() {
    local changes
    [[ $(git rev-parse HEAD) == "$sha" ]] || die "HEAD differs from requested SHA"
    [[ $action == build ]] || return 0
    changes=$(git status --porcelain --untracked-files=all)
    [[ -z $changes ]] || die "Expected a clean release checkout"
}

check_source

# A host with newer glibc can opt into a local Ubuntu 24.04 image. Use its
# immutable image ID, never pull at release time or mount the host home.
tools=$HOME/.local/share/skiff-linux-build
if [[ -f $tools/image ]]; then
    image=$(<"$tools/image")
    [[ $image =~ ^sha256:[0-9a-f]{64}$ ]] || die "Invalid Linux tool image ID"
    args=(--rm --pull=never --user "$(id -u):$(id -g)" --cap-drop=ALL
          --security-opt=no-new-privileges --workdir /src
          --mount "type=bind,src=$root,dst=/src,readonly")
    if [[ $action == build ]]; then
        mkdir -p -- target "$tools/cache" "$out"
        args+=(--mount "type=bind,src=$root/target,dst=/src/target"
               --mount "type=bind,src=$tools/cache,dst=/cache"
               --mount "type=bind,src=$out,dst=/out")
    else
        args+=(--network=none --read-only)
    fi
    exec docker run "${args[@]}" "$image" bash scripts/local-release/linux.sh \
        "$action" "$component" /out "$sha"
fi

failed=0
missing() { echo "linux.sh: need $*" >&2; failed=1; }
require() {
    local tool
    for tool in "$@"; do
        command -v "$tool" >/dev/null || missing "$tool"
    done
}
check_pin() {
    local file=$1 digest=$2 label=$3
    if [[ ! -f $file || ! -r $file || ! $digest =~ ^[0-9a-f]{64}$ ||
          $(sha256sum < "$file") != "$digest  -" ]]; then
        missing "$label with matching SHA-256"
    fi
}

require rustup rustc cargo cc tar gzip sha256sum readelf cmp awk sed grep mktemp
[[ -z ${CARGO_BUILD_TARGET:-} && -z ${CARGO_TARGET_DIR:-} ]] ||
    missing "default Cargo target and output directory"
if [[ $component != gpui ]]; then
    source scripts/server-bundle/version.sh
    require python3
    [[ $(zig version 2>/dev/null) == 0.17.0 ]] || missing "Zig 0.17.0"
    [[ $(cargo-zigbuild --version 2>/dev/null) =~ ^(cargo-)?zigbuild\ 0\.24\.0$ ]] ||
        missing "cargo-zigbuild 0.24.0"
    targets=$(rustup run stable rustc --version >/dev/null &&
        rustup target list --installed --toolchain stable) || missing "stable Rust"
    for arch in x86_64 aarch64; do
        grep -Fxq "$arch-unknown-linux-musl" <<< "$targets" ||
            missing "stable Rust target $arch-unknown-linux-musl"
    done
fi
if [[ $component != server ]]; then
    require clang cmake pkg-config dpkg-deb rpm rpmbuild file desktop-file-validate \
        mksquashfs appimagetool od tr
    for lib in fontconfig freetype2 xkbcommon-x11 xcb xcb-render xcb-shape xcb-xfixes \
               x11-xcb vulkan openssl alsa wayland-client; do
        pkg-config --exists "$lib" || missing "$lib development files"
    done
    gpui_rust=1.101.0
    rustup run "$gpui_rust" rustc -vV 2>/dev/null | grep -Fx 'host: x86_64-unknown-linux-gnu' >/dev/null ||
        missing "Rust $gpui_rust for x86_64-unknown-linux-gnu"
    check_pin "$(type -P appimagetool || true)" "${APPIMAGETOOL_SHA256:-}" APPIMAGETOOL_SHA256
    check_pin "${APPIMAGE_RUNTIME_FILE:-}" "${APPIMAGE_RUNTIME_SHA256:-}" \
        "APPIMAGE_RUNTIME_FILE and APPIMAGE_RUNTIME_SHA256"
fi
(( failed == 0 )) || exit 1
[[ $action == build ]] || exit 0

umask 022
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/assets"

verify_server() {
    python3 - "$1" "$2" "$server_version" "$(git rev-parse --short=12 HEAD)" <<'PY'
import hashlib, json, pathlib, re, subprocess, sys, tarfile

archive, arch, version, commit = sys.argv[1:]
target = f"{arch}-unknown-linux-musl"
stem = f"skiff-server-{version}-linux-{arch}"
protocol = re.search(r"pub const PROTOCOL: u32 = (\d+);",
                     pathlib.Path("crates/skiff-core/src/lib.rs").read_text())
files = {}
with tarfile.open(archive, "r:gz") as bundle:
    for name in ("skiffd", "skiff-host", "skiff", "install.sh",
                 "systemd/skiffd.service", "systemd/skiff-host.service"):
        member = bundle.getmember(f"{stem}/{name}")
        data = bundle.extractfile(member).read()
        files[name] = hashlib.sha256(data).hexdigest()
        if name.startswith("skiff"):
            binary = pathlib.Path("target", target, "release", name)
            elf = subprocess.check_output(["readelf", "-hld", binary], text=True)
            machine = "AArch64" if arch == "aarch64" else "Advanced Micro Devices X86-64"
            if (binary.read_bytes() != data or not member.mode & 0o111 or
                    machine not in elf or "INTERP" in elf or "(NEEDED)" in elf):
                sys.exit(f"Invalid static {target} executable: {name}")
    manifest = json.load(bundle.extractfile(f"{stem}/manifest.json"))
    if manifest != dict(name="skiff-server", version=version, server_version=version,
                        protocol=int(protocol[1]), os="linux", arch=arch, target=target,
                        commit=commit, build=commit, files=files):
        sys.exit(f"Invalid manifest in {archive}")
PY
}

if [[ $component != gpui ]]; then
    for arch in x86_64 aarch64; do
        RUSTUP_TOOLCHAIN=stable CARGO="cargo zigbuild" sh scripts/server-bundle/build.sh \
            "$arch-unknown-linux-musl" linux "$arch" "$work/assets"
        verify_server "$work/assets/skiff-server-$server_version-linux-$arch.tar.gz" "$arch"
    done
fi

if [[ $component != server ]]; then
    version=$(awk -F '"' '/^\[/ {pkg = ($0 == "[package]")} pkg && /^version *=/ {print $2; exit}' apps/gpui/Cargo.toml)
    RUNNER_TEMP=$work RUSTUP_TOOLCHAIN=$gpui_rust bash scripts/gpui/build.sh x86_64-unknown-linux-gnu
    bins=(skiff-gpui skiffd skiff-host skiff)
    for bin in "${bins[@]}"; do
        # Ubuntu 24.04 CI uses glibc 2.39. Newer hosts can link newer symbols.
        readelf -V "target/release/$bin" | awk '
            /Name: GLIBC_/ {
                split($3, v, /[_.]/)
                if (v[2]+0 > 2 || (v[2]+0 == 2 && v[3]+0 > 39)) exit 1
            }' || die "$bin exceeds the glibc 2.39 baseline"
    done
    bash apps/gpui/linux/package-all.sh "$root/target/release" "$work/gpui" "$version"
    stem=skiff-gpui-$version-linux-x86_64
    asset=$work/gpui/$stem
    [[ $(dpkg-deb -f "$asset.deb" Version) == "$version" &&
       $(dpkg-deb -f "$asset.deb" Architecture) == amd64 ]] || die "Invalid DEB"
    [[ $(rpm -qp --qf '%{VERSION}-%{ARCH}' "$asset.rpm") == "$version-x86_64" ]] || die "Invalid RPM"
    [[ $(od -An -tx1 -j8 -N3 "$asset.AppImage" | tr -d ' ') == 414902 ]] || die "Invalid AppImage"
    for bin in "${bins[@]}"; do
        tar -xOzf "$asset.tar.gz" "$stem/lib/skiff-gpui/$bin" | cmp - "target/release/$bin"
    done
    mv -- "$asset".{tar.gz,deb,rpm,AppImage} "$work/assets/"
fi

check_source
mkdir -p -- "$out"
for asset in "$work/assets/"*; do
    [[ ! -e $out/${asset##*/} && ! -L $out/${asset##*/} ]] || die "Already exists: ${asset##*/}"
done
mv -- "$work/assets/"* "$out/"
