#!/usr/bin/env bash
set -euo pipefail
export CARGO_BUILD_JOBS=8
export SKIFF_SOCKET="$RUNNER_TEMP/gpui-test.sock"
rustc -vV | grep -Fx "host: $1"
cargo build --locked --release --target-dir target -p skiffd -p skiff-host -p skiff-cli
cargo build --locked --release --manifest-path apps/gpui/Cargo.toml --target-dir target
cargo test --locked --release --manifest-path apps/gpui/Cargo.toml --target-dir target
