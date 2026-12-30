#!/usr/bin/env python3
"""Drive a pinned Linux and Mac release from Linux. See docs/release.md."""
import argparse
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import tomllib

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
PUBLISH_ENV = {}
SSH_ENV = {key: os.environ[key] for key in ("PATH", "HOME", "USER", "SSH_AUTH_SOCK")
           if key in os.environ}
MAC_ROOT = r"""
set -euo pipefail
base="$HOME/.cache/skiff/local-release"
clean() {
    [[ ! -L "$base/source" && -d "$base/source/.git" && ! -L "$base/source/.git" &&
       -f "$base/source/.git/skiff-local-release" ]] ||
        { echo "Refusing unmanaged Mac checkout" >&2; exit 1; }
    [[ "$(git rev-parse --show-toplevel)" == "$(pwd -P)" ]]
    status=$(GIT_OPTIONAL_LOCKS=0 git status --porcelain --untracked-files=all)
    [[ -z "$status" ]] || { echo "Dirty Mac checkout: $PWD" >&2; exit 1; }
}
"""
MAC_CHECK = MAC_ROOT + r"""
[[ ! -e "$base/lock" ]] || { echo "Mac release locked: $base/lock" >&2; exit 1; }
if [[ -e "$base/source" || -L "$base/source" ]]; then
    (cd "$base/source" && clean)
fi
bash -s -- check "$1" "$base/check" "$2"
"""
# Keep stdout exclusively for the checksums and file bytes. Never unpack a
# remote archive or use a remote filename as a destination.
MAC_BUILD = MAC_ROOT + r"""
umask 077
component=$1 sha=$2
shift 2
mkdir -p "$base"
cd "$base"
mkdir lock || { echo "Mac release locked: $base/lock" >&2; exit 1; }
out=
trap 'cd "$base"; rmdir lock; if [[ -n "$out" ]]; then rm -rf "$out"; fi' EXIT
{
    if mkdir source 2>/dev/null; then
        git init -q source
        touch source/.git/skiff-local-release
    fi
    cd source
    clean
    git index-pack --stdin --strict
    git checkout --quiet --detach --no-overwrite-ignore "$sha"
    clean
    [[ "$(git rev-parse HEAD)" == "$sha" ]]
    out=$(mktemp -d "$base/packages.XXXXXXXX")
    umask 022
    export CARGO_BUILD_JOBS=8
    bash scripts/local-release/macos.sh build "$component" "$out" "$sha" </dev/null
    clean
    [[ "$(git rev-parse HEAD)" == "$sha" ]]
    cd "$out"
    shopt -s nullglob dotglob
    files=(*)
    [[ ${#files[@]} == "$#" ]] || { echo "Unexpected Mac package set" >&2; exit 1; }
} >&2
for name do
    [[ -s "$name" && -f "$name" && ! -L "$name" ]]
    hash=$(shasum -a 256 "$name")
    printf '%s %s\n' "${hash%% *}" "$(stat -f %z "$name")"
    cat "$name"
done
"""


def require(ok, reason):
    if not ok:
        raise SystemExit(reason)


def mac_ssh(command):
    host = os.environ.get("SKIFF_MAC_HOST", "mac-mini.local")
    label = r"[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?"
    require(len(host) <= 253 and all(re.fullmatch(label, part) for part in host.split(".")),
            "Set SKIFF_MAC_HOST to a hostname, IPv4 address or SSH host alias")
    return ["ssh", "-oBatchMode=yes", "-oForwardAgent=no", "-oClearAllForwardings=yes",
            "-oSendEnv=-*", "-oStrictHostKeyChecking=yes", "--", host, command]


def git(*args):
    return subprocess.check_output(["git", *args], text=True).strip()


def pinned(sha):
    require(git("rev-parse", "HEAD") == sha and not git("status", "--porcelain", "-uall"),
            f"Expected a clean checkout at {sha}")


def version(directory):
    value = tomllib.loads(Path(directory, "Cargo.toml").read_text())["package"]["version"]
    require(re.fullmatch(r"\d+\.\d+\.\d+", value), f"Invalid version in {directory}")
    return value


def packages(component, platform):
    names = []
    if component != "gpui":
        server = version("crates/skiffd")
        require(server == version("crates/skiff-core"), "Server versions differ")
        names.extend(f"skiff-server-{server}-{platform}-{arch}.tar.gz"
                     for arch in ("x86_64", "aarch64"))
    if component != "server":
        prefix = "skiff-gpui-" + version("apps/gpui")
        if platform == "linux":
            names.extend(f"{prefix}-linux-x86_64.{ext}" for ext in ("tar.gz", "deb", "rpm", "AppImage"))
        else:
            names.extend(f"{prefix}-macos-aarch64.{ext}" for ext in ("dmg", "zip", "zip.sig"))
    return names


def digest(path):
    require(path.is_file() and not path.is_symlink() and path.stat().st_size, f"Invalid file: {path}")
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def collect(stream, out, names):
    for name in names:
        header = re.fullmatch(rb"([a-f0-9]{64}) ([1-9][0-9]*)\n", stream.readline(100))
        require(header, f"Missing Mac checksum or size for {name}")
        remaining = int(header[2])
        with (out / name).open("xb") as dest:
            while remaining:
                data = stream.read(min(remaining, 1024 * 1024))
                require(data, f"Incomplete Mac download: {name}")
                dest.write(data)
                remaining -= len(data)
        require(digest(out / name) == header[1].decode(), f"Mac checksum mismatch: {name}")
    require(not stream.read(1), "Unexpected output from Mac")


def mac_build(component, out, sha, names):
    command = shlex.join(["bash", "-c", MAC_BUILD, "release", component, sha, *names])
    # Only objects reachable from the pinned commit. No remote URL, credentials,
    # local configuration, other refs or files from the working directory.
    with subprocess.Popen(["git", "pack-objects", "--stdout", "--revs"],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as pack:
        pack.stdin.write((sha + "\n").encode())
        pack.stdin.close()
        with subprocess.Popen(mac_ssh(command), stdin=pack.stdout, stdout=subprocess.PIPE,
                              env=SSH_ENV) as remote:
            pack.stdout.close()
            collect(remote.stdout, out, names)
            require(remote.wait() == 0, "Mac build failed")
        require(pack.wait() == 0, "Source transfer failed")


def release_tests(state, sha):
    scope = []
    if "skiff-sessions.slice" in Path("/proc/self/cgroup").read_text():
        scope = ["systemd-run", "--user", "--scope", "--slice=app.slice", "--collect"]
    for name, command in [
        ("workspace", ["cargo", "test", "--workspace", "--no-fail-fast"]),
        ("pages", ["pnpm", "test"]),
        ("boundary", [sys.executable, "scripts/host-boundary/check.py"]),
    ]:
        marker = state / name
        if marker.exists():
            require(marker.read_text() == sha, f"Invalid test record: {marker}")
            continue
        pinned(sha)
        subprocess.run([*scope, "env", "-u", "SKIFF_SOCKET", "-u", "SKIFF_SESSION",
                        "-u", "SKIFF_SHELL", "-u", "XDG_RUNTIME_DIR", *command],
                       cwd="apps/desktop" if name == "pages" else ROOT, check=True)
        pinned(sha)
        with marker.open("x") as record:
            record.write(sha)


def platform_build(platform, component, state, sha, build):
    names = packages(component, platform)
    cache = state / platform
    record = cache / "checksums.json"
    require(not cache.is_symlink() and not record.is_symlink(), f"Invalid cache: {cache}")
    if build and not cache.exists():
        pinned(sha)
        with tempfile.TemporaryDirectory(dir=state) as scratch:
            stage = Path(scratch) / platform
            stage.mkdir()
            if platform == "linux":
                subprocess.run(["bash", HERE / "linux.sh", "build", component, stage, sha], check=True)
            else:
                mac_build(component, stage, sha, names)
            pinned(sha)
            require(set(stage.iterdir()) == {stage / name for name in names},
                    f"Unexpected {platform} package set")
            hashes = {name: digest(stage / name) for name in names}
            (stage / record.name).write_text(json.dumps(hashes))
            stage.rename(cache)
    require(record.is_file(), f"Run build first. Missing {record}")
    hashes = json.loads(record.read_text())
    require(set(hashes) == set(names), f"Unexpected package list in {record}")
    return hashes


def verify(component, out, sha, hashes):
    # Sign in isolation. Keep the entire set on success so a retry can
    # restore missing files without generating different minisign bytes.
    state = out.parent
    signed = state / "verified"
    expected = set(hashes)
    if component != "gpui":
        expected.update({"SHA256SUMS", "SHA256SUMS.minisig", "skiff-server.pub", "install.sh"})
        expected.update(name + ".minisig" for name in hashes if name.startswith("skiff-server-"))
    if component != "server":
        expected.update({"appcast.xml", "latest-gpui.json", "latest-gpui.json.sig"})

    def complete(folder):
        require(not folder.is_symlink() and {p.name for p in folder.iterdir()} == expected,
                f"Unexpected verified file set: {folder}")
        require(all(p.is_file() and not p.is_symlink() for p in folder.iterdir()),
                f"Invalid verified file in {folder}")

    if signed.exists():
        complete(signed)
        publisher("verify", component, signed, sha)
    else:
        with tempfile.TemporaryDirectory(dir=state) as scratch:
            stage = Path(scratch)
            for platform in ("linux", "macos"):
                for name in packages(component, platform):
                    path = state / platform / name
                    require(digest(path) == hashes[name], f"Changed package: {path}")
                    os.link(path, stage / name)
            publisher("verify", component, stage, sha)
            complete(stage)
            stage.rename(signed)
    for name in sorted(expected):
        dest = out / name
        if not dest.exists():
            with tempfile.TemporaryDirectory(dir=state) as scratch:
                copy = Path(scratch) / name
                shutil.copy2(signed / name, copy)
                os.link(copy, dest)
        require(digest(dest) == digest(signed / name), f"Changed artifact: {dest}")


def platform_checks(component, out, sha, platforms):
    if "linux" in platforms:
        subprocess.run(["bash", HERE / "linux.sh", "check", component, out, sha], check=True)
    if "macos" in platforms:
        command = shlex.join(["bash", "-c", MAC_CHECK, "release", component, sha])
        with (HERE / "macos.sh").open("rb") as script:
            subprocess.run(mac_ssh(command), stdin=script, env=SSH_ENV, check=True)


def prerequisites(component, out, sha, platforms):
    for tool in ("cargo", "pnpm", "sqlite3", "node"):
        require(shutil.which(tool), f"Missing {tool}")
    node = subprocess.check_output(["node", "-p", "process.versions.node"], text=True)
    require(tuple(map(int, node.strip().split("."))) >= (22, 6, 0), "Use Node 22.6 or newer")
    if "skiff-sessions.slice" in Path("/proc/self/cgroup").read_text():
        require(shutil.which("systemd-run"), "Run outside skiff-sessions.slice or install systemd-run")
    platform_checks(component, out, sha, platforms)
    publisher("check", component, out, sha)


def publisher(action, component, out, sha):
    pinned(sha)
    subprocess.run([sys.executable, HERE / "publish.py", action, component, out, sha],
                   env={**os.environ, **PUBLISH_ENV}, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("check", "build", "verify", "draft", "publish"))
    parser.add_argument("component", choices=("server", "gpui", "both"))
    parser.add_argument("--trial", choices=("linux", "macos"),
                        help="check or build unsigned packages on one platform (macos: server only)")
    args = parser.parse_args()
    component, action = args.component, args.action
    if args.trial and action not in ("check", "build"):
        parser.error("--trial is only available for check and build")
    if args.trial == "macos" and component != "server":
        parser.error("Mac trials support server only. GPUI requires signing and notarization.")
    os.chdir(ROOT)
    require(sys.platform == "linux", "Run on Linux")
    require(not os.environ.get("CARGO_TARGET_DIR"), "Use the default Cargo targets")
    os.environ.pop("SKIFF_TEST_DAEMON", None)
    os.environ.pop("SKIFF_TEST_CLI", None)
    os.environ.update(CARGO_BUILD_JOBS="8", GIT_OPTIONAL_LOCKS="0", PYTHONDONTWRITEBYTECODE="1")
    for key in ("SKIFF_SERVER_SIGNING_KEY", "SPARKLE_PRIVATE_KEY", "GH_TOKEN", "GITHUB_TOKEN",
                "SKIFF_SERVER_SIGNING_KEY_FILE", "SPARKLE_PRIVATE_KEY_FILE"):
        if key in os.environ:
            PUBLISH_ENV[key] = os.environ.pop(key)
    sha = git("rev-parse", "HEAD")
    require(re.fullmatch("[0-9a-f]{40}", sha), "Expected a full commit ID")
    pinned(sha)
    require(git("rev-parse", "--is-shallow-repository") == "false", "Fetch full history")
    if args.trial:
        trials = Path.home() / ".cache/skiff/local-release/trials" / sha
        platform_checks(component, trials / args.trial, sha, (args.trial,))
        if action == "build":
            trials.mkdir(mode=0o700, parents=True, exist_ok=True)
            trial = Path(tempfile.mkdtemp(prefix=component + "-", dir=trials))
            platform_build(args.trial, component, trial, sha, True)
            print(f"Unsigned trial {sha}  {trial / args.trial}", flush=True)
        return
    require(git("branch", "--show-current") == "main", "Release from main")
    root = Path.home() / ".cache/skiff/local-release" / sha
    state = root / component
    out = state / "artifacts"
    print(f"{sha}  {out}", flush=True)
    platforms = ("linux", "macos")
    if action == "check":
        prerequisites(component, out, sha, platforms)
        return
    require(not state.is_symlink() and not root.is_symlink(), "Unexpected release cache symlink")
    if action == "build":
        state.mkdir(mode=0o700, parents=True, exist_ok=True)
    require(state.is_dir(), "Run build first")
    with (root / ".lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        if action == "build":
            prerequisites(component, out, sha, [p for p in platforms if not (state / p).exists()])
            release_tests(root, sha)
            out.mkdir(exist_ok=True)
        require(out.is_dir() and not out.is_symlink(), f"Missing artifact directory: {out}")
        hashes = {}
        for platform in platforms:
            hashes.update(platform_build(platform, component, state, sha, action == "build"))
        if action in ("build", "verify"):
            verify(component, out, sha, hashes)
        else:
            publisher(action, component, out, sha)


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as error:
        sys.exit(f"{error.cmd[0]} failed (exit {error.returncode})")
    except (OSError, ValueError) as error:
        sys.exit(str(error))
