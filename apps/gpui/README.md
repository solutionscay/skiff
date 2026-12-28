# Skiff GPUI prototype

A native Rust client for a private local `skiffd`. The daemon owns the PTYs.
The client uses `skiff-client` to receive a snapshot and live output for each
session. Skiff's patched Alacritty and VTE crates decode those bytes. GPUI
draws the cells and routes text, keys and pointer events. The prototype has
its own Cargo workspace and lockfile.

## Build

Run these commands from the repository root with current stable Rust.
Linux needs the [GPUI 0.2.2 build dependencies](https://docs.rs/crate/gpui/0.2.2)
and a Vulkan driver. The prototype uses JetBrains Mono if available.

```sh
CARGO_BUILD_JOBS=8 cargo build --locked -p skiffd
CARGO_BUILD_JOBS=8 cargo build --locked --manifest-path apps/gpui/Cargo.toml --target-dir target
```

## Run on Linux

Use a private X11 display for clipboard tests. The following Bash block
uses the current X11 display. Copy and paste use that display's clipboard.
For a headless run, start Bash under `xvfb-run -a bash` first. Use a Vulkan
software driver such as Mesa Lavapipe with Xvfb.

The block starts a private daemon with a clean environment. It disables the
watcher and login shell probe. Closing the client normally leaves sessions
running. This block stops its daemon on exit and removes its temporary files.
Save any work outside the temporary home first.

```bash
(
  set -eu
  bin="$PWD/target/debug"
  tmp=$(mktemp -d)
  auth=${XAUTHORITY:-"$HOME/.Xauthority"}
  cd "$tmp"
  mkdir -m 700 runtime
  clean=(env -i PATH=/usr/bin:/bin LANG=C.UTF-8 SHELL=/bin/bash HOME="$tmp"
    XDG_RUNTIME_DIR="$tmp/runtime" XDG_CONFIG_HOME="$tmp/config"
    XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state" XDG_CACHE_HOME="$tmp/cache"
    SKIFF_SOCKET=./gp.sock SKIFF_WATCHER=0 SKIFF_SHELL_ENV=0)
  "${clean[@]}" "$bin/skiffd" &
  daemon=$!
  cleanup() {
    kill -TERM "$daemon" 2>/dev/null || true
    wait "$daemon" || true
    rm -rf -- "$tmp"
  }
  trap cleanup EXIT
  for i in {1..100}; do
    if [[ -S gp.sock ]]; then break; fi
    sleep .05
  done
  "${clean[@]}" DISPLAY="${DISPLAY:?X11 display required}" XAUTHORITY="$auth" "$bin/skiff-gpui"
)
```

The client rejects the default socket and `SKIFF_REAL_STATE=1`. Use a fresh
socket. It attaches to all running sessions there and resizes visible PTYs.
A temporary home does not sandbox commands.

## Controls

- An empty daemon starts with one shell. Ctrl+Shift+T opens another.
- Ctrl+Shift+D splits right. Ctrl+Shift+S splits down. Both start a shell
  and save the group. Click a group to reopen its layout.
- Click a session to show it alone. Ctrl+Shift+Up or Down steps through
  the tree. Click a pane or use Ctrl+Alt+Shift+Arrow to focus it.
- Scroll with the wheel. Drag to select, double-click a word or triple-click
  a line. Ctrl+Shift+C copies and Ctrl+Shift+V pastes. Ctrl+C goes to the PTY.

## Limits

Only Linux X11 was exercised. The Unix socket client limits platform support.
Check Wayland, macOS, font fallback, IME composition and non-US keys separately.
The renderer shapes each cell. It lacks terminal mouse reporting, extended
keyboard protocols and full cursor and text styles.

One client should control the socket. Reopen it to pick up sessions or groups
created elsewhere. There is no automatic reconnect, split dragging, slot
picker, project tree, remote Host, settings or localization. GPUI is pre-1.0.
Keep the lockfile when building. The archive dependency still needs an older
`libc` for `ENOATTR`.
