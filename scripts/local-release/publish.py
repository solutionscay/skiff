#!/usr/bin/env python3
"""Sign pinned local builds, resume drafts and explicitly publish prereleases."""
import argparse
import base64
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile

sys.dont_write_bytecode = True
SCRIPTS = Path(__file__).resolve().parents[1]
ROOT = SCRIPTS.parent
SERVER = SCRIPTS / "server-bundle"
sys.path[:0] = [str(SERVER), str(SCRIPTS / "gpui")]
from run import digest, packages, pinned, version
import prebuilt as server
import release as gpui
from prebuilt import require, API, REPO

GITHUB = "repos/" + REPO
# Remove inline credentials before spawning any child process.
KEYS = {name: os.environ.pop(name, "") for name in ("SKIFF_SERVER_SIGNING_KEY", "SPARKLE_PRIVATE_KEY")}


def output(*args):
    return subprocess.check_output(args, text=True).strip()


def credential(name):
    ref = name + "_FILE"
    if ref not in os.environ and KEYS[name].strip():
        return KEYS[name].strip()
    path = Path(os.environ.get(ref, ""))
    require(path.is_absolute() and path.is_file() and not path.stat().st_mode & 0o077,
            f"Set {ref} to an absolute file with mode 0600")
    value = path.read_text().strip()
    require(value, f"Empty {ref}")
    return value


def signing_key():
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
    from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat

    raw = base64.b64decode(credential("SPARKLE_PRIVATE_KEY"), validate=True)
    public = base64.b64decode(gpui.public_key())
    require(len(raw) == 32 or (len(raw) == 64 and raw[32:] == public),
            "Expected base64 Ed25519 seed or seed plus public key")
    key = Ed25519PrivateKey.from_private_bytes(raw[:32])
    require(key.public_key().public_bytes(Encoding.Raw, PublicFormat.Raw) == public,
            "Sparkle key differs from apps/gpui/updater.pub")
    return key


def configure_server(sha):
    # Use the same archive and signed installer checks as the prebuilt job.
    # The local build records supply the pins for this commit.
    v = version("crates/skiffd")
    require(v == version("crates/skiff-core"), "Server versions differ")
    protocol, = re.findall(r"^pub const PROTOCOL: u32 = ([0-9]+);$",
                           Path("crates/skiff-core/src/lib.rs").read_text(), re.M)
    server.VERSION, server.TAG, server.COMMIT = v, "server-v" + v, sha
    server.PIN = {"protocol": int(protocol), "sha256": {}}
    server.BUNDLES = {f"skiff-server-{v}-{system}-{arch}.tar.gz": (system, arch)
                      for system, arch in server.BUNDLES.values()}
    tool = shutil.which(os.environ.get("MINISIGN", "minisign"))
    require(tool, "Missing minisign")
    os.environ["MINISIGN"] = str(Path(tool).resolve())


def server_files(folder, secret):
    if secret:
        server.verify(folder, False)
        env = dict(PATH=os.environ["PATH"], LC_ALL="C", MINISIGN=os.environ["MINISIGN"],
                   SKIFF_SERVER_SIGNING_KEY=secret)
        public = subprocess.check_output(["sh", SERVER / "public-key.sh"], env=env, text=True)
        require(public.strip() == server.KEY.read_text().splitlines()[1], "Server key mismatch")
        subprocess.run(["sh", SERVER / "sign.sh", folder], env=env, check=True)
        subprocess.run(["sh", SERVER / "install-sh.sh", folder], check=True)
    return server.verify(folder, True)


def gpui_files(folder, signature, key):
    archive = folder / (gpui.MAC + "zip")
    gpui.verify(archive, signature)
    with zipfile.ZipFile(archive) as z:
        info = plistlib.loads(z.read("Skiff GPUI.app/Contents/Info.plist"))
        require(info["CFBundleIdentifier"] == "com.solutionscay.skiff.gpui" and
                info["CFBundleVersion"] == info["CFBundleShortVersionString"] == gpui.VERSION and
                info["SUPublicEDKey"] == gpui.public_key() and
                info["SUFeedURL"] == gpui.BASE + gpui.CHANNEL + "/" + gpui.APPCAST,
                "Wrong GPUI app or updater configuration")
    appcast = subprocess.check_output([sys.executable, "-B", "apps/gpui/macos/metadata.py",
                                       "appcast", gpui.VERSION, archive, signature])
    if key:
        manifest = (json.dumps(gpui.linux_manifest(folder), indent=2) + "\n").encode()
        (folder / gpui.MANIFEST).write_bytes(manifest)
        (folder / gpui.SIGNATURE).write_bytes(base64.b64encode(key.sign(manifest)))
        (folder / gpui.APPCAST).write_bytes(appcast)
    require((folder / gpui.APPCAST).read_bytes() == appcast, "Unexpected appcast")
    gpui.validate(folder, True)
    return gpui.assets(True)


def api(path, method="GET", **fields):
    payload = json.dumps(fields) if fields else None
    cmd = ["gh", "api", "-X", method, path]
    if payload:
        cmd.extend(["--input", "-"])
    return json.loads(subprocess.check_output(cmd, input=payload, text=True))


def check_tag(tag, sha):
    ref = "refs/tags/" + tag
    require(output("git", "rev-parse", ref + "^{commit}") == sha and
            api(f"{GITHUB}/git/ref/tags/{tag}")["object"]["sha"] == output("git", "rev-parse", ref),
            f"Local and upstream {tag} must identify the release commit")
    main = api(GITHUB + "/git/ref/heads/main")["object"]["sha"]
    subprocess.run(["git", "merge-base", "--is-ancestor", sha, main], check=True)
    key = server.KEY if tag.startswith("server-v") else "apps/gpui/updater.pub"
    subprocess.run(["git", "diff", "--quiet", sha, main, "--", key], check=True)


def lookup(component, tag):
    if component == "gpui":
        return gpui.releases(False, resume=True)[0]
    pages = json.loads(output("gh", "api", "--paginate", "--slurp", API + "?per_page=100"))
    found = None
    for page in pages:
        for item in page:
            name = item["tag_name"] or ""
            if name == tag:
                require(found is None, "Duplicate server release")
                found = item
            elif name.startswith("server-v") and not item["draft"]:
                require(gpui.number(name[8:]) < gpui.number(server.VERSION),
                        "Newer server release already published")
    return found


def validate_release(item, tag, sha, notes, expected, partial=False):
    require(item["tag_name"] == tag and item["target_commitish"] == sha and
            item["prerelease"] and (item["body"] or "").replace("\r\n", "\n").strip() == notes,
            f"Wrong release target, flags or notes for {tag}")
    missing = set(expected)
    for asset in item["assets"]:
        name = asset["name"]
        require(name in missing and asset["state"] == "uploaded" and
                asset["digest"] == expected[name], f"Unexpected or changed asset for {tag}: {name}")
        missing.remove(name)
    require(not missing or (partial and item["draft"]), f"Incomplete release {tag}")
    return missing


def submit(action, component, folder, sha, notes, expected):
    tag = server.TAG if component == "server" else gpui.TAG
    check_tag(tag, sha)
    item = lookup(component, tag)
    if item is None:
        require(action == "draft", f"Create the {tag} draft first")
        item = api(API, "POST", tag_name=tag, name=tag, target_commitish=sha, body=notes,
                   draft=True, prerelease=True, make_latest="false")
    path = f'{API}/{item["id"]}'
    missing = validate_release(item, tag, sha, notes, expected, partial=action == "draft")
    for name in sorted(missing):
        url = f"https://uploads.github.com/{path}/assets?name={name}"
        subprocess.run(["gh", "api", "--silent", "-X", "POST", url, "--input", folder / name,
                        "-H", "Content-Type: application/octet-stream"], check=True)
    current = api(path)
    validate_release(current, tag, sha, notes, expected)
    require(current["draft"] == item["draft"], "Release state changed")
    if action == "publish":
        if current["draft"]:
            check_tag(tag, sha)
            api(path, "PATCH", draft=False, prerelease=True, make_latest="false")
        published = api(path)
        validate_release(published, tag, sha, notes, expected)
        require(not published["draft"], f"{tag} remains a draft")
        if component == "gpui":
            os.environ["RELEASE_ID"] = str(published["id"])
            gpui.promote(folder.parent / "published", expected)
    print(item["html_url"])


def build_records(out, component, sha):
    state = out.parent
    require(state.name == component and state.parent.name == sha,
            "Expected the driver output for this component and commit")
    hashes = {}
    for platform in ("linux", "macos"):
        record = state / platform / "checksums.json"
        values = json.loads(record.read_bytes(), object_pairs_hook=server.unique)
        require(set(values) == set(packages(component, platform)), f"Unexpected files in {record}")
        hashes.update(values)
    for test in ("workspace", "pages", "boundary"):
        require((state.parent / test).read_text() == sha, f"Missing {test} result for {sha}")
    return hashes


def prepare(component, folder, out, hashes, verify):
    folder.mkdir()
    if component == "server":
        raw = set(server.BUNDLES)
        signed = raw | {"SHA256SUMS"}
        generated = {"SHA256SUMS", "skiff-server.pub", "install.sh"} | {
            name + ".minisig" for name in signed}
        for name, (system, arch) in server.BUNDLES.items():
            server.PIN["sha256"][system + "-" + arch] = hashes[name]
    else:
        generated = set(gpui.FEEDS)
        raw = gpui.assets(True) - generated
    # Keep complete signatures on retry. Minisign may generate different bytes.
    sign = verify and not all((out / name).is_file() for name in generated)
    for name in raw | (set() if sign else generated):
        path = out / name
        require(path.is_file() and not path.is_symlink(), f"Missing or invalid {name}")
        shutil.copyfile(path, folder / name)
        if name in raw:
            require(digest(folder / name) == hashes[name], f"Package changed: {name}")
    if component == "server":
        names = server_files(folder, credential("SKIFF_SERVER_SIGNING_KEY") if sign else None)
    else:
        sig = out / (gpui.MAC + "zip.sig")
        require(digest(sig) == hashes[sig.name], "ZIP signature changed")
        names = gpui_files(folder, sig.read_text().strip(), signing_key() if sign else None)
    expected = {name: "sha256:" + digest(folder / name) for name in names}
    if sign:
        for name in generated:
            os.replace(folder / name, out / name)
    return expected


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("check", "verify", "draft", "publish"))
    parser.add_argument("component", choices=("server", "gpui", "both"))
    parser.add_argument("out", type=Path)
    parser.add_argument("sha")
    args = parser.parse_args()
    action, component, out, sha = args.action, args.component, args.out, args.sha
    os.chdir(ROOT)
    os.umask(0o077)
    os.environ.update(GIT_OPTIONAL_LOCKS="0", GITHUB_SHA=sha, GH_HOST="github.com",
                      SKIFF_SERVER_LEGACY="0")
    require(out.is_absolute() and not out.is_symlink(), "Expected absolute OUT")
    require(re.fullmatch("[0-9a-f]{40}", sha), "Expected full commit SHA")
    pinned(sha)
    components = ("server", "gpui") if component == "both" else (component,)
    if "server" in components:
        configure_server(sha)
    if "gpui" in components:
        gpui.configure("gpui-v" + version("apps/gpui"))

    if action == "verify":
        os.environ.pop("GH_TOKEN", None)
        os.environ.pop("GITHUB_TOKEN", None)
    if action == "check":
        require(shutil.which("gh") and "--slurp" in output("gh", "api", "--help"),
                "Expected gh with api --slurp")
        subprocess.run(["gh", "auth", "token", "--hostname", "github.com"],
                       stdout=subprocess.DEVNULL, check=True)
        if "server" in components:
            credential("SKIFF_SERVER_SIGNING_KEY")
        if "gpui" in components:
            signing_key()
        return
    require(out.is_dir(), "Missing artifact directory")
    hashes = build_records(out, component, sha)
    with tempfile.TemporaryDirectory(dir=out.parent) as temp:
        jobs = []
        for name in components:
            folder = Path(temp) / name
            expected = prepare(name, folder, out, hashes, action == "verify")
            if action != "verify":
                path = out / (name + ".md")
                require(path.is_file() and not path.is_symlink(), f"Missing notes: {path}")
                notes = path.read_text().strip()
                require(notes, f"Empty notes: {path}")
                jobs.append((name, folder, sha, notes, expected))
        if action == "publish":
            latest = api(API + "/latest")
            require(re.fullmatch(r"(?:tauri-)?v[0-9]+\.[0-9]+\.[0-9]+", latest["tag_name"]),
                    "GitHub Latest is not a Classic release")
        for job in jobs:
            pinned(sha)
            submit(action, *job)
            if action == "publish":
                require(api(API + "/latest")["id"] == latest["id"], "GitHub Latest changed")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
