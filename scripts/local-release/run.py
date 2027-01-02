#!/usr/bin/env python3
"""Drive a pinned Linux and Mac release from Linux. See docs/release.md."""
import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
from contextlib import ExitStack, chdir, contextmanager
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
CACHE = Path.home() / ".cache/skiff/local-release"
HOLD = CACHE / "HOLD"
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


def held():
    try:
        HOLD.lstat()
    except FileNotFoundError:
        return False
    return True


def checkpoint(phase):
    if not held():
        return
    raise SystemExit(f"Release held before {phase} ({HOLD}). "
                     "After approval, run scripts/local-release/run.py resume "
                     "and repeat the stopped command.")


@contextmanager
def short_checkout(sha, trial):
    # Unix socket limits apply to the real path, including Cargo's test paths.
    checkpoint("clone")
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="skr-") as scratch:
        source = Path(scratch) / "src"
        subprocess.run(["git", "clone", "--quiet", "--no-checkout", ROOT, source], check=True)
        with chdir(source):
            ref = ["--detach"] if trial else ["-B", "main"]
            subprocess.run(["git", "checkout", "--quiet", *ref, sha], check=True)
            pinned(sha)
            yield Path(scratch)


def mac_ssh(command):
    host = os.environ.get("SKIFF_MAC_HOST", "")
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
            names.append(f"{prefix}-macos-aarch64.unsigned.tar")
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
        require(remaining <= 1200 << 20, "Oversized Mac upload")
        with (out / name).open("xb") as dest:
            while remaining:
                data = stream.read(min(remaining, 1024 * 1024))
                require(data, f"Incomplete Mac download: {name}")
                dest.write(data)
                remaining -= len(data)
        require(digest(out / name) == header[1].decode(), f"Mac checksum mismatch: {name}")
    require(not stream.read(1), "Unexpected output from Mac")


def mac_build(component, out, sha, names, log):
    command = shlex.join(["bash", "-c", MAC_BUILD, "release", component, sha, *names])
    # Only objects reachable from the pinned commit. No remote URL, credentials,
    # local configuration, other refs or files from the working directory.
    with subprocess.Popen(["git", "pack-objects", "--stdout", "--revs"],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log) as pack:
        pack.stdin.write((sha + "\n").encode())
        pack.stdin.close()
        with subprocess.Popen(mac_ssh(command), stdin=pack.stdout, stdout=subprocess.PIPE,
                              stderr=log, env=SSH_ENV) as remote:
            pack.stdout.close()
            collect(remote.stdout, out, names)
            require(remote.wait() == 0, "Mac build failed")
        require(pack.wait() == 0, "Source transfer failed")


def pnpm_command():
    if shutil.which("pnpm"):
        return ["pnpm"]
    require(shutil.which("corepack"), "Missing pnpm or Corepack")
    # Use the cached package manager without downloading or installing a shim.
    return ["env", "COREPACK_ENABLE_NETWORK=0", "corepack", "pnpm"]


def record_skipped_tests(state, sha):
    pinned(sha)
    marker = state / "skipped-tests"
    if marker.exists():
        require(not marker.is_symlink() and marker.is_file() and marker.read_text() == sha,
                f"Invalid skip record: {marker}")
        return
    with marker.open("x") as record:
        record.write(sha)


def release_tests(state, sha, scratch):
    checkpoint("tests")
    if not (state / "pages").exists():
        dependencies = ROOT / "apps/desktop/node_modules"
        require(dependencies.is_dir(), "Install desktop dependencies in apps/desktop")
        Path("apps/desktop/node_modules").symlink_to(dependencies, target_is_directory=True)
    scope = []
    if "skiff-sessions.slice" in Path("/proc/self/cgroup").read_text():
        scope = ["systemd-run", "--user", "--scope", "--slice=app.slice", "--collect"]
    commands = [
        ("workspace", [[sys.executable, "scripts/local-release/workspace.py"]]),
        # The Classic type check, then the page tests.
        ("pages", [["npx", "tsc", "--noEmit", "-p", "."], [*pnpm_command(), "test"]]),
        ("boundary", [[sys.executable, "scripts/host-boundary/check.py"],
                      [sys.executable, "-m", "unittest", "discover", "-s", "scripts/host-boundary",
                       "-p", "test_*.py"]]),
    ]

    def run_phase(name, phase):
        marker = state / name
        if marker.exists():
            require(marker.read_text() == sha, f"Invalid test record: {marker}")
            return
        pinned(sha)
        for command in phase:
            checkpoint(f"{name} tests")
            subprocess.run([*scope, "env", "-u", "SKIFF_SOCKET", "-u", "SKIFF_SESSION",
                            "-u", "SKIFF_SHELL", "-u", "XDG_RUNTIME_DIR", f"TMPDIR={scratch}", *command],
                           cwd="apps/desktop" if name == "pages" else ".", check=True)
        pinned(sha)
        with marker.open("x") as record:
            record.write(sha)

    with ThreadPoolExecutor(max_workers=len(commands)) as pool:
        jobs = [pool.submit(run_phase, name, phase) for name, phase in commands]
        for job in as_completed(jobs):
            job.result()


def platform_build(platform, component, state, sha, build, log=None):
    names = packages(component, platform)
    cache = state / platform
    record = cache / "checksums.json"
    require(not cache.is_symlink() and not record.is_symlink(), f"Invalid cache: {cache}")
    if build and not cache.exists():
        pinned(sha)
        with tempfile.TemporaryDirectory(dir=state) as scratch:
            stage = Path(scratch) / platform
            stage.mkdir()
            checkpoint(f"{platform} build")
            if platform == "linux":
                subprocess.run(["bash", "scripts/local-release/linux.sh", "build", component, stage, sha],
                               stdout=log, stderr=log, check=True)
            else:
                mac_build(component, stage, sha, names, log)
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


def build_platforms(platforms, component, state, sha):
    hashes = {}
    errors = []
    with ExitStack() as logs, ThreadPoolExecutor(max_workers=len(platforms)) as pool:
        jobs = {}
        for platform in platforms:
            log = None
            if not (state / platform).exists():
                log = logs.enter_context(tempfile.NamedTemporaryFile(
                    dir=state, prefix=f"{platform}-", suffix=".log", delete=False))
                print(f"{platform} build log: {log.name}", flush=True)
            job = pool.submit(platform_build, platform, component, state, sha, True, log)
            jobs[job] = platform
        for job in as_completed(jobs):
            platform = jobs[job]
            try:
                result = job.result()
            except (Exception, SystemExit) as error:
                # require() raises SystemExit. Let the other platform finish and cache its work.
                errors.append(f"{platform} failed: {error}")
            else:
                hashes.update(result)
                print(f"{platform} ready: {len(result)} packages", flush=True)
    if errors:
        raise SystemExit("\n".join(errors))
    return hashes


def verify(component, out, sha, hashes):
    checkpoint("package verification")
    # Restore missing exports from the pinned platform caches.
    for platform in ("linux", "macos"):
        for name in packages(component, platform):
            path = out.parent / platform / name
            require(digest(path) == hashes[name], f"Changed package: {path}")
            dest = out / name
            if not dest.exists():
                with tempfile.TemporaryDirectory(dir=out.parent) as scratch:
                    copy = Path(scratch) / name
                    shutil.copyfile(path, copy)
                    os.link(copy, dest)
            require(digest(dest) == hashes[name], f"Changed artifact: {dest}")
    publisher("verify", component, out, sha)


def platform_checks(component, out, sha, platforms):
    if "linux" in platforms:
        checkpoint("linux check")
        subprocess.run(["bash", "scripts/local-release/linux.sh", "check", component, out, sha], check=True)
    if "macos" in platforms:
        checkpoint("macos check")
        command = shlex.join(["bash", "-c", MAC_CHECK, "release", component, sha])
        with (HERE / "macos.sh").open("rb") as script:
            subprocess.run(mac_ssh(command), stdin=script, env=SSH_ENV, check=True)


def prerequisites(component, out, sha, platforms):
    checkpoint("prerequisites")
    for tool in ("cargo", "sqlite3", "node", "npx"):
        require(shutil.which(tool), f"Missing {tool}")
    node = subprocess.check_output(["node", "-p", "process.versions.node"], text=True)
    require(tuple(map(int, node.strip().split("."))) >= (22, 6, 0), "Use Node 22.6 or newer")
    subprocess.run([*pnpm_command(), "--version"], cwd="apps/desktop", check=True)
    if "skiff-sessions.slice" in Path("/proc/self/cgroup").read_text():
        require(shutil.which("systemd-run"), "Run outside skiff-sessions.slice or install systemd-run")
    platform_checks(component, out, sha, platforms)
    publisher("check", component, out, sha)


def publisher(action, component, out, sha):
    pinned(sha)
    checkpoint(action)
    subprocess.run([sys.executable, HERE / "publish.py", action, component, out, sha],
                   env={**os.environ, **PUBLISH_ENV}, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    for name in ("hold", "resume", "status"):
        commands.add_parser(name)
    commands.add_parser("push").add_argument("ref", help="main or refs/tags/COMPONENT-vX.Y.Z")
    for name in ("check", "build", "verify", "draft", "publish"):
        command = commands.add_parser(name)
        command.add_argument("component", choices=("server", "gpui", "both"))
        if name in ("check", "build"):
            command.add_argument("--trial", choices=("linux", "macos"),
                                 help="check or build unsigned packages on one platform")
        if name == "build":
            command.add_argument("--skip-tests", action="store_true",
                                 help="skip the release test suite for build gpui only")
    parser.set_defaults(skip_tests=False, trial=None)
    args = parser.parse_args()
    action = args.action
    if action in ("hold", "resume", "status"):
        if action == "hold":
            CACHE.mkdir(parents=True, exist_ok=True, mode=0o700)
            if not held():
                HOLD.touch(mode=0o600, exist_ok=False)
        elif action == "resume":
            HOLD.unlink(missing_ok=True)
        print(f"Release hold {'set' if held() else 'clear'} ({HOLD})")
        return
    checkpoint(action)
    os.chdir(ROOT)
    if action == "push":
        ref = args.ref
        require(git("branch", "--show-current") == "main", "Release from main")
        sha = git("rev-parse", "HEAD")
        pinned(sha)
        if ref != "main":
            require(re.fullmatch(r"refs/tags/(server|gpui|tauri)-v\d+\.\d+\.\d+", ref),
                    "Expected main or a release tag ref")
            require(git("cat-file", "-t", ref) == "tag" and git("rev-parse", ref + "^{}") == sha,
                    "Expected an annotated tag at HEAD")
        checkpoint(f"push {ref}")
        subprocess.run(["git", "push", "--no-follow-tags", "origin", ref], check=True)
        return
    component = args.component
    if args.skip_tests and (component != "gpui" or action != "build" or args.trial):
        parser.error("--skip-tests is only available for build gpui without --trial")
    require(sys.platform == "linux", "Run on Linux")
    require(not os.environ.get("CARGO_TARGET_DIR"), "Use the default Cargo targets")
    os.environ.pop("SKIFF_TEST_DAEMON", None)
    os.environ.pop("SKIFF_TEST_CLI", None)
    os.environ.update(CARGO_BUILD_JOBS="8", GIT_OPTIONAL_LOCKS="0", PYTHONDONTWRITEBYTECODE="1")
    for key in ("APPLE_CERTIFICATE", "APPLE_CERTIFICATE_PASSWORD", "APPLE_ID", "APPLE_PASSWORD",
                "APPLE_TEAM_ID", "APPLE_SIGNING_IDENTITY", "SKIFF_SERVER_SIGNING_KEY", "SPARKLE_PRIVATE_KEY",
                "GH_TOKEN", "GITHUB_TOKEN",
                "SKIFF_SERVER_SIGNING_KEY_FILE", "SPARKLE_PRIVATE_KEY_FILE"):
        if key in os.environ:
            value = os.environ.pop(key)
            if key in ("GH_TOKEN", "GITHUB_TOKEN"):
                PUBLISH_ENV[key] = value
    sha = git("rev-parse", "HEAD")
    require(re.fullmatch("[0-9a-f]{40}", sha), "Expected a full commit ID")
    pinned(sha)
    require(git("rev-parse", "--is-shallow-repository") == "false", "Fetch full history")
    if not args.trial:
        require(git("branch", "--show-current") == "main", "Release from main")
    if action in ("check", "build"):
        with short_checkout(sha, args.trial) as scratch:
            run(args, sha, scratch)
    else:
        run(args, sha, None)


def run(args, sha, scratch):
    action, component = args.action, args.component
    if args.trial:
        trials = CACHE / "trials" / sha
        platform_checks(component, trials / args.trial, sha, (args.trial,))
        if action == "build":
            trials.mkdir(mode=0o700, parents=True, exist_ok=True)
            trial = Path(tempfile.mkdtemp(prefix=component + "-", dir=trials))
            platform_build(args.trial, component, trial, sha, True)
            print(f"Unsigned trial {sha}  {trial / args.trial}", flush=True)
        return
    root = CACHE / sha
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
            if not args.skip_tests:
                if component == "gpui":
                    # A normal retry must not inherit a previous test exemption.
                    (state / "skipped-tests").unlink(missing_ok=True)
                release_tests(root, sha, scratch)
            out.mkdir(exist_ok=True)
        require(out.is_dir() and not out.is_symlink(), f"Missing artifact directory: {out}")
        if action == "build":
            checkpoint("platform builds")
            hashes = build_platforms(platforms, component, state, sha)
            if args.skip_tests:
                record_skipped_tests(state, sha)
        else:
            hashes = {}
            for platform in platforms:
                hashes.update(platform_build(platform, component, state, sha, False))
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
