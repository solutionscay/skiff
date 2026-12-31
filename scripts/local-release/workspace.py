"""Build once, then run the workspace test binaries in parallel on Linux."""
from concurrent.futures import ThreadPoolExecutor, as_completed
import json
from pathlib import Path
import subprocess
import sys

CARGO = ["cargo", "test", "--workspace", "--no-fail-fast"]


def binaries():
    build = subprocess.run([*CARGO, "--no-run", "--message-format=json-render-diagnostics"],
                           stdout=subprocess.PIPE, check=True)
    # Start long integration tests first. This only affects their order.
    slow = {"watcher", "events_disk", "attention", "headless_install"}
    first, other = [], []
    for line in build.stdout.splitlines():
        item = json.loads(line)
        if item["reason"] == "compiler-artifact" and item["profile"]["test"] and item["executable"]:
            tests = first if item["target"]["name"] in slow else other
            tests.append((Path(item["executable"]), Path(item["manifest_path"]).parent))
    if not first and not other:
        sys.exit("Cargo reported no workspace test binaries")
    return first + other


def main():
    tests = binaries()
    failures = []
    with ThreadPoolExecutor(max_workers=4) as pool:
        jobs = {pool.submit(subprocess.run, [exe], cwd=root, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT): exe for exe, root in tests}
        for job in as_completed(jobs):
            result = job.result()
            print(f"Running {jobs[job].name}", flush=True)
            sys.stdout.buffer.write(result.stdout)
            sys.stdout.flush()
            if result.returncode:
                failures.append(jobs[job].name)
    # Cargo does not emit doctest executables with --no-run.
    if subprocess.run([*CARGO, "--doc"]).returncode:
        failures.append("doctests")
    if failures:
        sys.exit("Failed workspace tests: " + ", ".join(failures))


if __name__ == "__main__":
    main()
