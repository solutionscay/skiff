# Local Linux package

Use native Linux binaries from the same checkout and target directory.
In the [build instructions](../README.md#build), include `-p skiff-host`
in the workspace command with `-p skiffd -p skiff-cli`. The client needs X11,
a Vulkan driver and the system libraries used by the build.

From the repository root, run `apps/gpui/linux/package.sh target/release target/gpui-local`.
The output directory must be new. It receives a folder and a matching
`skiff-gpui-<workspace version>-linux-<machine>.tar.gz`. Use `target/debug` for a debug build.

Keep the folder intact. Only `bin/skiff-gpui` belongs on PATH. The launcher
uses the private copies in `lib/skiff-gpui` and clears inherited `APPIMAGE`
and `SKIFF_HOST_BIN`. The desktop entry uses the [default launch mode](../README.md#run-with-your-agents).
It claims no file types or URLs. Packaging registers nothing.

## Verify staging without launching Skiff

Run from the repository root with prebuilt binaries and `desktop-file-utils`.

```sh
(
set -eu
bins=target/release
tmp=$(mktemp -d)
trap 'rm -r -- "$tmp"' EXIT
stage=$(apps/gpui/linux/package.sh --stage-only "$bins" "$tmp/out")
for bin in skiff-gpui skiffd skiff skiff-host; do
    test -x "$stage/lib/skiff-gpui/$bin"
    cmp "$bins/$bin" "$stage/lib/skiff-gpui/$bin"
done
test -x "$stage/bin/skiff-gpui"
test "$(ls -A "$stage/bin")" = skiff-gpui
desktop-file-validate "$stage/share/applications/skiff-gpui.desktop"
find "$stage" -type f -printf '%P\n' | sort
)
```
