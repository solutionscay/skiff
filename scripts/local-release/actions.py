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

from hybrid import (API, api, fingerprint, gpui, hashes, inputs, outputs, receipt,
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


def publish(pin, request):
    item = release(pin)
    final = validate_release(item, pin, item["draft"])
    require(final == request["final"], "Approved assets changed")
    receipt(pin, request["run"], final)
    download(item, final)
    validate_final(pin, final)
    latest = api(API + "/latest")
    require(re.fullmatch(r"(?:tauri-)?v[0-9]+\.[0-9]+\.[0-9]+", latest["tag_name"]),
            "Latest must be Classic")
    current = release(pin)
    require(validate_release(current, pin, item["draft"]) == final, "Release changed")
    if current["draft"]:
        api(f'{API}/{pin["id"]}', "PATCH", draft=False, prerelease=True, make_latest="false")
    require(validate_release(release(pin), pin, False) == final, "Published asset mismatch")
    if pin["component"] == "gpui":
        os.environ["RELEASE_ID"] = str(pin["id"])
        gpui.promote(WORK / "published", {k: "sha256:" + v for k, v in final.items()})
    require(api(API + "/latest")["id"] == latest["id"], "Classic Latest changed")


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
