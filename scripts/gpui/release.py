"""Build and verify GPUI feeds. Only the rolling prerelease permits replacement."""
import base64
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tomllib
import xml.etree.ElementTree as ET

from updater_key import public_key

REPO = "solutionscay/skiff"
BASE = f"https://github.com/{REPO}/releases/download/"
CHANNEL = "gpui-channel"
# The GPUI release that owns GitHub Latest also carries copies of these two
# files: Classic's update feed and the server installer. The addresses under
# releases/latest/download that installed apps and the guides use keep working.
# They are not GPUI assets. The feed checks ignore them.
CARRIED = ("latest.json", "install.sh")
MANIFEST = "latest-gpui.json"
SIGNATURE = MANIFEST + ".sig"
APPCAST = "appcast.xml"
FEEDS = (SIGNATURE, MANIFEST, APPCAST)
SPARKLE = "{http://www.andymatuschak.org/xml-namespaces/sparkle}"
FORMATS = ("tar.gz", "deb", "rpm", "AppImage")


def configure(tag):
    global TAG, VERSION, LINUX, MAC
    TAG = tag
    VERSION = tag.removeprefix("gpui-v")
    require(tag == "gpui-v" + VERSION, "Invalid GPUI tag")
    number(VERSION)
    LINUX = f"skiff-gpui-{VERSION}-linux-x86_64."
    MAC = f"skiff-gpui-{VERSION}-macos-aarch64."


def require(condition, reason):
    if not condition:
        raise SystemExit(reason)


def number(version):
    require(re.fullmatch(r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}", version),
            "Invalid GPUI version")
    return tuple(map(int, version.split(".")))


def output(*args):
    return subprocess.check_output(args, text=True).strip()


def check_ref(promoting=False):
    sha = os.environ["GITHUB_SHA"]
    if promoting or os.environ["MODE"] == "draft":
        public_key()
        subprocess.run(["git", "merge-base", "--is-ancestor", sha,
                        "refs/remotes/origin/main"], check=True)
        ref = "refs/tags/" + TAG
        require(output("git", "rev-parse", ref + "^{commit}") == sha,
                "GPUI tag points at another commit")
    cargo = output("git", "show", sha + ":apps/gpui/Cargo.toml")
    require(tomllib.loads(cargo)["package"]["version"] == VERSION, "Wrong GPUI package version")


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def assets(signed):
    names = {LINUX + ext for ext in FORMATS} | {MANIFEST, MAC + "dmg", MAC + "zip"}
    if signed:
        names.update(FEEDS)
    return names


def check_files(folder, names):
    require({p.name for p in folder.iterdir()} == names, "Unexpected or missing GPUI assets")
    for path in folder.iterdir():
        require(not path.is_symlink() and path.is_file() and path.stat().st_size,
                "Invalid GPUI asset")


def linux_manifest(folder):
    entries = {}
    for ext in FORMATS:
        name = LINUX + ext
        entries[ext] = {"url": BASE + TAG + "/" + name, "sha256": digest(folder / name)}
    return {"version": VERSION, "linux": {"x86_64": entries}}


def unique(pairs):
    require(len(dict(pairs)) == len(pairs), "Duplicate JSON key")
    return dict(pairs)


def verify(path, signature):
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey

    key = base64.b64decode(public_key())
    Ed25519PublicKey.from_public_bytes(key).verify(
        base64.b64decode(signature, validate=True), path.read_bytes())


def validate(folder, signed):
    check_files(folder, assets(signed))
    manifest = folder / MANIFEST
    require(json.loads(manifest.read_bytes(), object_pairs_hook=unique) == linux_manifest(folder),
            "Linux feed does not match packages")
    if not signed:
        return
    verify(manifest, (folder / SIGNATURE).read_text().strip())
    root = ET.parse(folder / APPCAST).getroot()
    require(root.tag == "rss" and len(root.findall("channel")) == 1, "Invalid RSS")
    item, = root.findall(".//item")
    enclosure, = root.findall(".//enclosure")
    archive = folder / (MAC + "zip")
    require(root.find("channel/item") is item and item.find("enclosure") is enclosure and
            enclosure.get("url") == BASE + TAG + "/" + archive.name and
            enclosure.get("length") == str(archive.stat().st_size), "Wrong Sparkle archive")
    for field in ("version", "shortVersionString"):
        key = SPARKLE + field
        require([node.text for node in item.findall(key)] == [VERSION] and
                key not in enclosure.attrib, "Wrong Sparkle version")
    verify(archive, enclosure.attrib[SPARKLE + "edSignature"])


def gh(*args):
    return output("gh", *args, "--repo", REPO)


def release_pages():
    page = 1
    while True:
        items = json.loads(output("gh", "api", f"repos/{REPO}/releases?per_page=100&page={page}"))
        require(isinstance(items, list), "Expected a GitHub release list")
        yield items
        if len(items) < 100:
            return
        page += 1


def releases(promoting, *, resume=False):
    source = channel = None
    for page in release_pages():
        for release in page:
            tag = release["tag_name"] or ""
            if tag == CHANNEL:
                require(channel is None and release["prerelease"] and not release["draft"]
                        and not release.get("immutable"), "Invalid GPUI channel")
                channel = release
            elif tag == TAG:
                # A draft is a prerelease. A published GPUI release is a normal release.
                require(source is None and (release["prerelease"] or not release["draft"]) and
                        (resume or (promoting and not release["draft"] and
                                    str(release["id"]) == os.environ["RELEASE_ID"])),
                        "GPUI release already exists or publication does not match")
                source = release
            elif tag.startswith("gpui-v") and not release["draft"]:
                require(number(tag[6:]) < number(VERSION), "Newer GPUI release already published")
    if channel:
        require(channel["name"].startswith("GPUI ") and
                number(channel["name"][5:]) <= number(VERSION), "Invalid channel version")
    if promoting:
        require(source is not None, "Missing published GPUI release")
    return source, channel


def promote(folder, expected=None):
    source, channel = releases(True)
    listed = [a for a in source["assets"] if a["name"] not in CARRIED]
    require(len(listed) == len(assets(True)) and {a["name"] for a in listed} == assets(True),
            "Invalid published assets")
    if expected is not None:
        require({a["name"]: a["digest"] for a in listed} == expected,
                "Published assets differ from the local release")
    gh("release", "download", TAG, "--dir", folder)
    for name in CARRIED:
        (folder / name).unlink(missing_ok=True)
    for asset in listed:
        require(asset["state"] == "uploaded" and
                asset["digest"] == "sha256:" + digest(folder / asset["name"]),
                "Published asset digest mismatch")
    validate(folder, True)
    files = [folder / name for name in FEEDS]
    title = "GPUI " + VERSION
    if channel is None:
        gh("release", "create", CHANNEL, "--target", os.environ["GITHUB_SHA"],
           "--title", title, "--notes", "", "--prerelease", "--latest=false")
        _, channel = releases(True)
        require(channel, "Missing GPUI channel")

    current = {a["name"]: a["digest"] for a in channel["assets"]}
    require(len(current) == len(channel["assets"]) and current.keys() <= set(FEEDS),
            "Unexpected GPUI channel asset")
    # Check actual feed versions too, even if someone edited the release title.
    prior = folder / "prior"
    if current:
        gh("release", "download", CHANNEL, "--dir", prior)
    if MANIFEST in current:
        old = json.loads((prior / MANIFEST).read_bytes(), object_pairs_hook=unique)
        require(number(old["version"]) <= number(VERSION), "Linux feed is newer")
    if APPCAST in current:
        old, = ET.parse(prior / APPCAST).findall(".//item/" + SPARKLE + "version")
        require(number(old.text) <= number(VERSION), "Sparkle feed is newer")
    # Record the high-water mark first. A retry can finish a partial upload.
    if channel["name"] != title:
        gh("release", "edit", CHANNEL, "--title", title, "--prerelease", "--latest=false")
    for path in files:
        if current.get(path.name) != "sha256:" + digest(path):
            gh("release", "upload", CHANNEL, path, "--clobber")

    _, channel = releases(True)
    require(channel and channel["name"] == title and
            {a["name"]: a["digest"] for a in channel["assets"] if a["state"] == "uploaded"}
            == {path.name: "sha256:" + digest(path) for path in files},
            "GPUI channel verification failed")


def main(command, directory="dist"):
    folder = Path(directory)
    if command == "check":
        check_ref()
    elif command == "preflight":
        public_key()
        releases(False)
    elif command in ("manifest", "check-linux"):
        names = {LINUX + ext for ext in FORMATS}
        if command == "manifest":
            check_files(folder, names)
            (folder / MANIFEST).write_text(json.dumps(linux_manifest(folder), indent=2) + "\n")
        else:
            check_files(folder, names | {MANIFEST})
            require(json.loads((folder / MANIFEST).read_bytes(), object_pairs_hook=unique)
                    == linux_manifest(folder), "Linux manifest mismatch")
    elif command == "validate":
        validate(folder, os.environ["MODE"] == "draft")
    elif command == "draft":
        require(os.environ["MODE"] == "draft", "Invalid mode")
        check_ref()
        validate(folder, True)
        releases(False)
        gh("release", "create", TAG, "--draft", "--prerelease", "--latest=false",
           "--verify-tag", "--title", "GPUI " + VERSION,
           "--generate-notes", *sorted(folder.iterdir()))
    elif command == "promote":
        check_ref(promoting=True)
        promote(folder)
    else:
        raise SystemExit("Unknown GPUI command")


if __name__ == "__main__":
    configure(os.environ["TAG"])
    main(*sys.argv[1:])
