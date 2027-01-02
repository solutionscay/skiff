#!/usr/bin/env bash
# Offline by default. See docs/release.md for the release sequence.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
exec "${PYTHON:-python3}" - "$@" <<'PY'
import argparse
from datetime import date
import json
import os
from pathlib import Path
import re
import subprocess
import sys
if sys.version_info < (3, 11):
    sys.exit("Use Python 3.11 or newer. Set PYTHON to its executable.")
import tomllib


def git(*args):
    return subprocess.check_output(["git", *args], text=True).strip()


def require(condition, message):
    if not condition:
        sys.exit(message)


def numbers(version):
    require(re.fullmatch(r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}", version),
            f"Expected X.Y.Z, got {version!r}")
    return tuple(map(int, version.split(".")))


def bump(old, part):
    values = list(numbers(old))
    if part in ("major", "minor", "patch"):
        index = ("major", "minor", "patch").index(part)
        values[index] += 1
        values[index + 1:] = [0] * (2 - index)
        return ".".join(map(str, values))
    require(numbers(part) > numbers(old), f"{part} must exceed {old}")
    return part


manifests = {
    "server": ["crates/skiffd/Cargo.toml", "crates/skiff-core/Cargo.toml"],
    "tauri": ["Cargo.toml"],
    "gpui": ["apps/gpui/Cargo.toml"],
}
groups = {"both": ("tauri", "gpui"), "all": tuple(manifests)}
parser = argparse.ArgumentParser(prog="scripts/release.sh", allow_abbrev=False,
                                 description="Preview by default. Never pushes or publishes.")
parser.add_argument("target", choices=[*manifests, *groups])
parser.add_argument("part", nargs="?", help="patch (default), minor, major or a single target's X.Y.Z")
action = parser.add_mutually_exclusive_group()
action.add_argument("--prepare", action="store_true", help="edit versions and refresh lockfiles")
action.add_argument("--tag", action="store_true", help="tag the committed versions locally")
parser.add_argument("--dry-run", action="store_true", help="preview either action without writes")
args = parser.parse_args()
targets = groups.get(args.target, (args.target,))
if args.tag and args.part:
    parser.error("--tag reads committed versions and takes no bump")
if len(targets) > 1 and args.part not in (None, "major", "minor", "patch"):
    parser.error("select one target for an exact version")

write = (args.prepare or args.tag) and not args.dry_run
if write:
    sys.dont_write_bytecode = True
    sys.path.insert(0, "scripts/local-release")
    from run import checkpoint
    checkpoint("tag" if args.tag else "prepare")
    head = git("rev-parse", "HEAD")
    require(git("branch", "--show-current") == "main", "Release from main.")
    require(not git("status", "--porcelain"), "Commit or stash changes first.")
    require(git("rev-parse", "--is-shallow-repository") == "false", "Fetch the full history first.")
    if args.prepare:
        require(head == git("rev-parse", "origin/main"),
                "Start preparation from origin/main.")

# Ignore rolling channels and unrelated tags. Legacy releases shipped both
# Tauri and the server. Their tag numbers describe only the desktop.
history = git("tag", "--merged", "HEAD", "--sort=-version:refname").splitlines()


def previous(prefix):
    return next((tag for tag in history if re.fullmatch(prefix + r"[0-9]+\.[0-9]+\.[0-9]+", tag)), None)


def version(path):
    data = tomllib.loads(Path(path).read_text())
    if path == "Cargo.toml":
        data = data["workspace"]
    return data["package"]["version"]


def replace(path, pattern, replacement):
    text, count = re.subn(pattern, replacement, Path(path).read_text(), flags=re.MULTILINE)
    require(count == 1, f"Expected one matching entry in {path}")
    edits[path] = text


server, core = map(version, manifests["server"])
require(server == core, "skiffd and skiff-core versions differ.")
numbers(server)
if "server" not in targets:
    print(f"Server unchanged. Verify published server-v{server} before desktop rollout.", flush=True)

tags = []
edits = {}
for target in targets:
    paths = manifests[target]
    old = version(paths[0])
    numbers(old)
    new = old if args.tag else bump(old, args.part or "patch")
    prefix = target + "-v"
    tag = prefix + new
    last = previous(prefix)
    if not last and target != "gpui":
        last = previous("v")
    print(f"{target}  {old} -> {tag}  changelog: {last + '..HEAD' if last else 'HEAD (first release)'}", flush=True)
    require(not git("tag", "--list", tag), f"Tag {tag} already exists.")
    if last and (last.startswith(prefix) or target == "tauri"):
        require(numbers(new) > numbers(last.split("v")[-1]), f"{tag} must advance past {last}.")
    tags.append(tag)

    if not args.tag:
        for path in paths:
            replace(path, rf'^version = "{re.escape(old)}"$', f'version = "{new}"')
    if target == "tauri":
        package = "apps/desktop/package.json"
        require(json.loads(Path(package).read_text())["version"] == old, "Tauri package version mismatch.")
        metadata = "apps/desktop/src-tauri/linux/com.solutionscay.skiff.metainfo.xml"
        if args.tag:
            require(f'<release version="{old}"' in Path(metadata).read_text(), "Missing AppStream version.")
        else:
            replace(package, rf'^  "version": "{re.escape(old)}",$', f'  "version": "{new}",')
            replace(metadata, r"^  <releases>$",
                    f'  <releases>\n    <release version="{new}" date="{date.today()}"/>')

if edits:
    locks = ["apps/gpui/Cargo.lock"]
    if args.target != "gpui":
        locks.insert(0, "Cargo.lock")
    print("Files:", *edits, *locks)
if not write:
    sys.exit(0)

if args.tag:
    for tag in tags:
        checkpoint(f"tag {tag}")
        subprocess.run(["git", "tag", "-a", tag, "-m", tag, head], check=True)
else:
    boundary = [sys.executable, "scripts/host-boundary/check.py"]
    subprocess.run(boundary, check=True)
    checkpoint("version edits")
    for path, text in edits.items():
        Path(path).write_text(text)
    for lock in locks:
        subprocess.run(["cargo", "metadata", "--offline", "--format-version", "1",
                        "--manifest-path", str(Path(lock).with_name("Cargo.toml"))],
                       env=dict(os.environ, CARGO_BUILD_JOBS="8"), stdout=subprocess.DEVNULL, check=True)
    subprocess.run(boundary, check=True)
    print("Review and commit the changes before tagging.")
PY
