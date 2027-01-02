#!/usr/bin/env python3
"""Verify local release inputs and drive one trusted signing workflow per component."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

sys.dont_write_bytecode = True
from run import ROOT, checkpoint, digest, git, packages, pinned, require
from hybrid import (ACTIONS, API, WORKFLOW, api, check_ref, configure, fingerprint,
                    inputs, lookup, outputs, receipt, release, server, title, upload,
                    validate_pin, validate_release, verify_inputs)


def verify_build(component, out, sha):
    state = out.parent
    expected = Path.home() / ".cache/skiff/local-release" / sha / component / "artifacts"
    require(out == expected and out.is_dir() and not any(
        p.is_symlink() for p in (out, state, state.parent)), "Expected the pinned release directory")
    skip = state / "skipped-tests"
    if component == "gpui" and (skip.exists() or skip.is_symlink()):
        require(not skip.is_symlink() and skip.is_file() and skip.read_text() == sha,
                f"Invalid skip record: {skip}")
        print(f"Skipped GPUI release tests by request (--skip-tests) for {sha}.", flush=True)
    else:
        for test in ("workspace", "pages", "boundary"):
            marker = state.parent / test
            require(not marker.is_symlink() and marker.is_file() and marker.read_text() == sha,
                    f"Missing {test} result for {sha}")
    hashes = {}
    for platform in ("linux", "macos"):
        record = state / platform / "checksums.json"
        require(not record.is_symlink() and not record.parent.is_symlink(), "Invalid cache record")
        values = json.loads(record.read_bytes(), object_pairs_hook=server.unique)
        require(set(values) == set(packages(component, platform)), f"Unexpected files in {record}")
        hashes.update(values)
    return hashes


def dispatch(stage, component, request):
    path = f"{ACTIONS}/workflows/{WORKFLOW}"
    label = title(stage, request)
    sha = request["sha"] if stage == "draft" else request["pin"]["sha"]

    def find():
        runs = api(path + "/runs?branch=main&event=workflow_dispatch&head_sha=" + sha +
                   "&per_page=100")["workflow_runs"]
        return next((r for r in runs if r["display_title"] == label), None)

    run = find()
    if run and run["status"] == "completed" and run["conclusion"] != "success":
        # Preserve the signed artifact when only staging failed.
        checkpoint(f"{stage} retry for {component}")
        api(f'{ACTIONS}/runs/{run["id"]}/rerun-failed-jobs', "POST")
        attempt = run["run_attempt"] + 1
    else:
        attempt = 1
    if not run:
        checkpoint(f"{stage} dispatch for {component}")
        api(path + "/dispatches", "POST", ref="main", inputs={
            "component": component, "stage": stage, "ticket": fingerprint(request),
            "request": json.dumps(request, separators=(",", ":"))})
        for _ in range(30):
            time.sleep(3)
            run = find()
            if run:
                break
    require(run, "Cannot identify the dispatched workflow. Inspect Actions before retrying.")
    print(run["html_url"], flush=True)
    deadline = time.monotonic() + 90 * 60
    while run["status"] != "completed" or run["run_attempt"] < attempt:
        require(time.monotonic() < deadline, "Workflow still pending. Repeat this command to resume.")
        checkpoint(f"{stage} workflow wait for {component}")
        time.sleep(10)
        run = api(f'{ACTIONS}/runs/{run["id"]}')
    require(run["head_sha"] == sha and run["display_title"] == label and
            run["conclusion"] == "success", "Workflow failed. Inspect its log before retrying.")
    return run["id"]


def read_notes(component, out):
    path = out / (component + ".md")
    require(path.is_file() and not path.is_symlink() and 0 < path.stat().st_size <= 125000,
            f"Missing or invalid notes: {path}")
    notes = path.read_text().strip()
    require(notes, "Empty notes")
    return notes


def prepare(stage, component, sha, out, raw, notes):
    tag = configure(component, sha)
    pin = dict(component=component, tag=tag, sha=sha, raw=raw, notes=fingerprint(notes),
               object=git("rev-parse", "refs/tags/" + tag + "^{tag}"))
    check_ref(pin)
    item = lookup(component, tag)
    record = out.parent / (component + "-draft.json")
    require(not record.is_symlink(), "Invalid draft record")
    if record.exists():
        saved = json.loads(record.read_bytes(), object_pairs_hook=server.unique)
        require(item and saved == dict(pin, id=item["id"]), "Draft ID or pinned request changed")
        pin = saved
    else:
        require(stage == "draft" and not item, "Expected a new draft or its original local record")
        checkpoint(f"draft creation for {component}")
        item = api(API, "POST", tag_name=tag, name=tag, target_commitish=sha, body=notes,
                   draft=True, prerelease=True, make_latest="false")
        pin["id"] = item["id"]
        validate_release(item, pin)
        with record.open("x") as stream:
            json.dump(pin, stream)
    validate_pin(pin, component, sha)
    return pin


def submit(stage, pin, folder, state):
    component = pin["component"]
    item = release(pin)
    current = validate_release(item, pin, item["draft"])
    proof = state / (component + "-signed.json")
    require(not proof.is_symlink(), "Invalid signed draft record")
    if stage == "draft" and not proof.exists():
        require(current.keys() <= pin["raw"].keys() | outputs(component)
                and all(current[k] == v for k, v in pin["raw"].items() if k in current),
                "Unexpected draft contents")
        require(item["draft"], "Expected a draft")
        if current.keys() <= pin["raw"].keys():
            upload(pin, folder, current, pin["raw"])
        # A previous attempt may already have uploaded signed files. Only
        # its original job can finish staging or attest to the complete set.
        run = dispatch(stage, component, pin)
        item = release(pin)
        current = validate_release(item, pin)
        receipt(pin, run, current)
        with proof.open("x") as stream:
            json.dump(dict(pin=pin, run=run, final=current), stream)
    else:
        require(proof.is_file(), "Run draft first")
        approved = json.loads(proof.read_bytes(), object_pairs_hook=server.unique)
        require(set(approved) == {"pin", "run", "final"}
                and approved["pin"] == pin and approved["final"] == current,
                "Release differs from the signed draft")
        receipt(pin, approved["run"], current)
        if stage == "publish":
            dispatch(stage, component, approved)
            item = release(pin)
            require(validate_release(item, pin, False) == current, "Published release changed")
    if stage != "preflight":
        print(item["html_url"], flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("check", "verify", "draft", "publish"))
    parser.add_argument("component", choices=("server", "gpui", "both"))
    parser.add_argument("out", type=Path)
    parser.add_argument("sha")
    args = parser.parse_args()
    action, component, out, sha = args.action, args.component, args.out, args.sha
    checkpoint(action)
    os.chdir(ROOT)
    os.umask(0o077)
    os.environ.update(GIT_OPTIONAL_LOCKS="0", GH_HOST="github.com")
    require(out.is_absolute() and git("branch", "--show-current") == "main", "Release from main")
    pinned(sha)
    components = ("server", "gpui") if component == "both" else (component,)
    if action == "check":
        for name in components:
            configure(name, sha)
        subprocess.run(["gh", "auth", "token", "--hostname", "github.com"],
                       stdout=subprocess.DEVNULL, check=True)
        return
    values = verify_build(component, out, sha)
    with tempfile.TemporaryDirectory(dir=out.parent) as temp:
        jobs = []
        for name in components:
            configure(name, sha)
            folder = Path(temp) / name
            folder.mkdir()
            raw = {k: values[k] for k in inputs(name)}
            for filename in raw:
                path = out / filename
                require(path.is_file() and not path.is_symlink() and digest(path) == raw[filename],
                        f"Changed build input: {filename}")
                shutil.copyfile(path, folder / filename)
            verify_inputs(name, folder, raw)
            jobs.append((name, folder, raw))
        if action == "verify":
            return
        notes = {name: read_notes(name, out) for name in components}
        plans = []
        for name, folder, raw in jobs:
            pinned(sha)
            checkpoint(f"{action} preparation for {name}")
            pin = prepare(action, name, sha, out, raw, notes[name])
            if action == "publish":
                # Check both approvals before publishing the server in a joint release.
                submit("preflight", pin, folder, out.parent)
            plans.append((pin, folder))
        for pin, folder in plans:
            pinned(sha)
            checkpoint(f"{action} for {pin['component']}")
            submit(action, pin, folder, out.parent)


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as error:
        sys.exit(f"{error.cmd[0]} failed (exit {error.returncode})")
    except (OSError, ValueError) as error:
        sys.exit(str(error))
