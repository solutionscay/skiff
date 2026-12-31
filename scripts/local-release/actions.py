"""Run only from the pinned hybrid workflow on upstream main."""
import json
import os
import plistlib
import re
from pathlib import Path
import shutil
import subprocess
import sys
import zipfile

from hybrid import (API, api, digest, fingerprint, gpui, hashes, inputs, outputs, receipt,
                    release, require, server, server_pins, upload, validate_pin,
                    validate_release, verify_inputs)

WORK = Path(os.environ["RUNNER_TEMP"]) / "hybrid"
FILES = WORK / "files"
SIGNED = WORK / "generated"


def download(item, expected):
    FILES.mkdir(parents=True)
    for asset in item["assets"]:
        name = asset["name"]
        if name not in expected:
            continue
        with (FILES / name).open("xb") as stream:
            subprocess.run(["gh", "api", f'{API}/assets/{asset["id"]}',
                            "-H", "Accept: application/octet-stream"], stdout=stream, check=True)
    require(hashes(FILES, expected) == expected, "Downloaded asset mismatch")


def emit(name, value):
    with open(os.environ["GITHUB_OUTPUT"], "a") as stream:
        print(f"{name}={value}", file=stream)


def fetch(pin):
    item = release(pin)
    require(validate_release(item, pin) == pin["raw"], "Unexpected unsigned inputs")
    download(item, pin["raw"])
    verify_inputs(pin["component"], FILES, pin["raw"], WORK / "bin")
    SIGNED.mkdir()
    if pin["component"] == "gpui":
        (SIGNED / gpui.MANIFEST).write_text(json.dumps(gpui.linux_manifest(FILES), indent=2) + "\n")
        emit("version", gpui.VERSION)


def collect(pin):
    component = pin["component"]
    if component == "server":
        server_pins(pin["raw"])
        server.verify(FILES, True)
        for name in outputs(component) - inputs(component):
            (FILES / name).rename(SIGNED / name)
    gpui.check_files(SIGNED, outputs(component) - inputs(component))
    final = hashes(SIGNED, outputs(component) - inputs(component))
    final.update(hashes(FILES, outputs(component) & inputs(component)))
    require(all(pin["raw"][k] == final[k] for k in inputs(component) & outputs(component)),
            "Signer changed a build input")
    emit("digest", fingerprint(final))


def validate_final(pin, final):
    component = pin["component"]
    require(hashes(FILES, outputs(component)) == final, "Signed asset digest mismatch")
    if component == "server":
        server_pins(pin["raw"])
        server.verify(FILES, True)
    else:
        gpui.validate(FILES, True)
        with zipfile.ZipFile(FILES / (gpui.MAC + "zip")) as archive:
            info = plistlib.loads(archive.read("Skiff GPUI.app/Contents/Info.plist"))
        require(info["CFBundleIdentifier"] == "com.solutionscay.skiff.gpui" and
                info["CFBundleVersion"] == info["CFBundleShortVersionString"] == gpui.VERSION and
                info["SUPublicEDKey"] == gpui.public_key() and
                info["SUFeedURL"] == gpui.BASE + gpui.CHANNEL + "/" + gpui.APPCAST,
                "Wrong GPUI app or updater configuration")


def stage(pin):
    component = pin["component"]
    generated = outputs(component) - inputs(component)
    gpui.check_files(SIGNED, generated)
    original = {k: v for k, v in pin["raw"].items() if k in outputs(component)}
    final = original | hashes(SIGNED, generated)
    require(fingerprint(final) == os.environ["SIGNED_DIGEST"], "Signing job digest mismatch")
    item = release(pin)
    current = validate_release(item, pin)
    combined = pin["raw"] | final
    # A retry may find some signed uploads or a completed draft.
    require(current == final or pin["raw"].items() <= current.items() <= combined.items(),
            "Draft inputs changed during signing")
    download(item, original)
    for name in generated:
        shutil.copyfile(SIGNED / name, FILES / name)
    validate_final(pin, final)
    if current != final:
        upload(pin, FILES, current, combined)
        if component == "gpui":
            item = release(pin)
            require(validate_release(item, pin) == combined, "Draft changed before cleanup")
            archive, = [a for a in item["assets"] if a["name"] == gpui.MAC + "unsigned.tar"]
            api(f'{API}/assets/{archive["id"]}', "DELETE")
    require(validate_release(release(pin), pin) == final, "Incomplete signed draft")


def carried():
    """Copy Classic's update feed and the server installer from their newest releases.

    Installed Classic apps read releases/latest/download/latest.json. The feed
    names its own release in each package address, and each package has its
    signature in the feed, so the same bytes under the GPUI release give
    Classic the same update.
    """
    sources = {"latest.json": r"(?:tauri-)?v([0-9]+\.[0-9]+\.[0-9]+)",
               "install.sh": r"server-v([0-9]+\.[0-9]+\.[0-9]+)"}
    found = {}
    for page in gpui.release_pages():
        for item in page:
            for name, pattern in sources.items():
                match = re.fullmatch(pattern, item["tag_name"] or "")
                asset = [a for a in item["assets"] if a["name"] == name]
                if (not match or item["draft"] or len(asset) != 1
                        or name == "latest.json" and item["prerelease"]):
                    continue
                rank = gpui.number(match[1])
                if name not in found or rank > found[name][0]:
                    found[name] = rank, item["tag_name"], asset[0]
    require(found.keys() == sources.keys(), "Missing the Classic feed or the server installer")
    folder = WORK / "carried"
    folder.mkdir()
    for name, (_, tag, asset) in found.items():
        with (folder / name).open("xb") as stream:
            subprocess.run(["gh", "api", f'{API}/assets/{asset["id"]}',
                            "-H", "Accept: application/octet-stream"], stdout=stream, check=True)
        require(asset["state"] == "uploaded" and 0 < asset["size"] <= 1 << 20
                and asset["digest"] == "sha256:" + digest(folder / name), f"Changed {name} in {tag}")
    rank, tag, _ = found["latest.json"]
    feed = json.loads((folder / "latest.json").read_bytes(), object_pairs_hook=server.unique)
    base = f"https://github.com/{server.REPO}/releases/download/{tag}/"
    require(gpui.number(feed["version"]) == rank and feed["platforms"]
            and all(p["url"].startswith(base) and p["signature"]
                    for p in feed["platforms"].values()), "Invalid Classic feed")
    line = "release_tag='" + found["install.sh"][1] + "'"
    require(line in (folder / "install.sh").read_text().splitlines(), "Invalid server installer")
    return {name: folder / name for name in sources}


def publish(pin, request):
    item = release(pin)
    final = validate_release(item, pin, item["draft"])
    require(final == request["final"], "Approved assets changed")
    receipt(pin, request["run"], final)
    download(item, final)
    validate_final(pin, final)
    # A GPUI release takes GitHub Latest. A server release leaves it alone.
    lead = pin["component"] == "gpui"
    latest = api(API + "/latest")
    current = release(pin)
    require(validate_release(current, pin, item["draft"]) == final, "Release changed")
    copies = carried() if lead else {}
    wanted = {name: "sha256:" + digest(path) for name, path in copies.items()}
    # The copies go up before the release is public, so Latest never lacks them.
    for asset in current["assets"]:
        if asset["name"] in wanted and asset["digest"] != wanted[asset["name"]]:
            api(f'{API}/assets/{asset["id"]}', "DELETE")
    present = {a["name"] for a in release(pin)["assets"]}
    for name, path in copies.items():
        if name not in present:
            url = f'https://uploads.github.com/{API}/{pin["id"]}/assets?name={name}'
            subprocess.run(["gh", "api", "--silent", "-X", "POST", url, "--input", path,
                            "-H", "Content-Type: application/octet-stream"], check=True)
    if current["draft"]:
        api(f'{API}/{pin["id"]}', "PATCH", draft=False, prerelease=not lead,
            make_latest="true" if lead else "false")
    require(validate_release(release(pin), pin, False) == final, "Published asset mismatch")
    if lead:
        os.environ["RELEASE_ID"] = str(pin["id"])
        gpui.promote(WORK / "published", {k: "sha256:" + v for k, v in final.items()})
    now = api(API + "/latest")
    require(now["id"] == (pin["id"] if lead else latest["id"]), "Wrong GitHub Latest")
    require({a["name"]: a["digest"] for a in now["assets"] if a["name"] in wanted} == wanted,
            "Latest lacks the Classic feed or the server installer")


def main(command):
    env = os.environ
    require(env["GITHUB_REPOSITORY"] == server.REPO and env["GITHUB_REF"] == "refs/heads/main"
            and env["GITHUB_EVENT_NAME"] == "workflow_dispatch", "Expected upstream main")
    request = json.loads(env["REQUEST"], object_pairs_hook=server.unique)
    require(fingerprint(request) == env["TICKET"], "Request digest mismatch")
    pin = request["pin"] if command == "publish" else request
    validate_pin(pin, env["COMPONENT"], env["GITHUB_SHA"])
    if command == "publish":
        require(set(request) == {"pin", "run", "final"}, "Invalid publication request")
        publish(pin, request)
    else:
        {"fetch": fetch, "collect": collect, "stage": stage}[command](pin)


if __name__ == "__main__":
    main(sys.argv[1])
