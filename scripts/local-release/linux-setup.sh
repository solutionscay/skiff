#!/usr/bin/env bash
# Provision a local Ubuntu 24.04 package builder. Send only verified tools to Docker.
set -euo pipefail
export CARGO_BUILD_JOBS=8
cd -- "$(dirname -- "$0")/../.."
tools=$HOME/.local/share/skiff-linux-build
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT

fetch() {
    local name=$1 digest=$2 url=$3
    curl -qfsSL --retry 3 --proto '=https' "$url" -o "$work/$name"
    printf '%s  %s\n' "$digest" "$work/$name" | sha256sum --check
}

# Pins from rustup, PyPI ziglang and the two GitHub release asset digests.
# If a continuous release changes, review the new digests before updating.
fetch rustup-init dd881cd289f588cae10e098b675fe77e2dc66cba7246a2ef2381f33a0f363c13 \
    https://static.rust-lang.org/rustup/archive/1.29.4/x86_64-unknown-linux-gnu/rustup-init
fetch zig 97079827064a7492cce5541ceb438ae8003ce1e54e399676da2d62fb7a5dc08b \
    https://files.pythonhosted.org/packages/fe/6f/e1c380fe61db36cb464d5d4d18c557338812500986885373e2550d4ebf6b/ziglang-0.17.0-py3-none-manylinux_2_12_x86_64.manylinux2010_x86_64.musllinux_1_1_x86_64.whl
fetch appimagetool e8c1169c4af66c3184d7ee110713d4be04befe671fa358e2c1591ee840553b03 \
    https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage
fetch type2-runtime 617aa77314d57c8b8e4fae9c3f0b35af7b30d5529cb69e98f64f92510ed98a46 \
    https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-x86_64

cat > "$work/Dockerfile" <<'DOCKER'
FROM ubuntu@sha256:541f4bc68ba6724c7bbf055e3f8e9fd1be134f690a5521a22e7904249ed82f09
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    build-essential ca-certificates git curl python3 unzip pkg-config clang cmake libfontconfig-dev \
    libfreetype-dev libxkbcommon-x11-dev libxcb1-dev libxcb-render0-dev libxcb-shape0-dev \
    libxcb-xfixes0-dev libx11-xcb-dev libvulkan-dev libssl-dev libasound2-dev libwayland-dev \
    desktop-file-utils dpkg-dev file rpm squashfs-tools zstd libfuse2t64 && rm -rf /var/lib/apt/lists/*
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo CARGO_BUILD_JOBS=8 PATH=/opt/cargo/bin:$PATH
COPY --chmod=755 rustup-init /tmp/rustup-init
RUN /tmp/rustup-init -y --no-modify-path --profile minimal --default-toolchain stable && \
    rustup target add --toolchain stable x86_64-unknown-linux-musl aarch64-unknown-linux-musl && \
    rustup toolchain install 1.101.0 --profile minimal
RUN cargo install --locked cargo-zigbuild@0.24.0 && cargo-zigbuild --version
COPY zig /tmp/zig.whl
RUN unzip -q /tmp/zig.whl -d /opt && ln -s /opt/ziglang/zig /usr/local/bin/zig && zig version
COPY --chmod=755 appimagetool /usr/local/bin/appimagetool
COPY --chmod=644 type2-runtime /opt/runtime-x86_64
ENV APPIMAGE_RUNTIME_FILE=/opt/runtime-x86_64 APPIMAGETOOL_SHA256=e8c1169c4af66c3184d7ee110713d4be04befe671fa358e2c1591ee840553b03 APPIMAGE_RUNTIME_SHA256=617aa77314d57c8b8e4fae9c3f0b35af7b30d5529cb69e98f64f92510ed98a46
ENV HOME=/cache CARGO_HOME=/cache/cargo
DOCKER

docker build -t skiff-linux-build:noble --iidfile "$work/image" "$work"
image=$(<"$work/image")
docker run --rm --pull=never --read-only --network=none --user "$(id -u):$(id -g)" \
    --mount "type=bind,src=$PWD,dst=/src,readonly" --workdir /src \
    "$image" bash scripts/local-release/linux.sh check both /out "$(git rev-parse HEAD)"
mkdir -p -- "$tools"
mv -- "$work/image" "$tools/image"
