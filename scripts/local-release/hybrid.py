"""Shared validation for local builds and trusted main workflow jobs."""
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import tarfile

from run import ROOT, checkpoint, digest, git, packages, require, version
import mac_inputs

SCRIPTS = ROOT / "scripts"
sys.path[:0] = [str(SCRIPTS / "server-bundle"), str(SCRIPTS / "gpui")]
import prebuilt as server
import release as gpui

REPO = "repos/" + server.REPO
API = REPO + "/releases"
ACTIONS = REPO + "/actions"
WORKFLOW = "hybrid-release.yml"
MAX_SIZE = 1200 << 20


def fingerprint(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True, separators=(",", ":")).encode()).hexdigest()


def api(path, method="GET", **fields):
    cmd = ["gh", "api", "-X", method, path]
    if fields:
        cmd.extend(["--input", "-"])
    result = subprocess.check_output(cmd, input=json.dumps(fields) if fields else None, text=True)
    return json.loads(result) if result.strip() else None


def configure(component, sha):
    require(component in ("server", "gpui") and re.fullmatch("[a-f0-9]{40}", sha),
            "Invalid component or commit")
    if component == "gpui":
        gpui.configure("gpui-v" + version("apps/gpui"))
        gpui.public_key()
        return gpui.TAG
    v = version("crates/skiffd")
    require(v == version("crates/skiff-core"), "Server versions differ")
    protocol, = re.findall(r"^pub const PROTOCOL: u32 = ([0-9]+);$",
                           Path("crates/skiff-core/src/lib.rs").read_text(), re.M)
    server.VERSION, server.TAG, server.COMMIT = v, "server-v" + v, sha
    server.PIN = {"protocol": int(protocol), "sha256": {}}
    server.BUNDLES = {f"skiff-server-{v}-{system}-{arch}.tar.gz": (system, arch)
                      for system, arch in server.BUNDLES.values()}
    return server.TAG


def inputs(component):
    return set(packages(component, "linux") + packages(component, "macos"))


def outputs(component):
    if component == "gpui":
        return gpui.assets(True)
    signed = set(server.BUNDLES) | {"SHA256SUMS"}
    return signed | {name + ".minisig" for name in signed} | {"install.sh", "skiff-server.pub"}


def hashes(folder, names):
    return {name: digest(folder / name) for name in names}


def validate_hashes(values, expected):
    require(isinstance(values, dict) and values.keys() == expected and
            all(re.fullmatch("[0-9a-f]{64}", h) for h in values.values()), "Bad asset pins")


def server_pins(raw):
    server.PIN["sha256"] = {system + "-" + arch: raw[name]
                            for name, (system, arch) in server.BUNDLES.items()}


def linux_packages(folder):
    # The packaging host already compared each executable with its build.
    # Check package formats and the portable archive without executing or extracting it.
    for ext, magic in (("deb", b"!<arch>\n"), ("rpm", b"\xed\xab\xee\xdb"),
                       ("AppImage", b"\x7fELF")):
        with (folder / (gpui.LINUX + ext)).open("rb") as stream:
            head = stream.read(20)
        require(head.startswith(magic), "Wrong Linux package format")
        if ext == "AppImage":
            require(head[8:11] == b"AI\2" and head[18:20] == b">\0", "Wrong AppImage")
    root = gpui.LINUX[:-1]
    binaries = {root + "/lib/skiff-gpui/" + name for name in mac_inputs.PROGRAMS}
    linux = ROOT / "apps/gpui/linux"
    metadata = "com.solutionscay.skiff.gpui.metainfo.xml"
    static = {
        root + "/LICENSE": ROOT / "LICENSE",
        root + "/bin/skiff-gpui": linux / "launcher.sh",
        root + "/share/applications/skiff-gpui.desktop": linux / "skiff-gpui.desktop",
        root + "/share/metainfo/" + metadata: linux / metadata,
    }
    for size, icon in ((32, "32x32"), (128, "128x128"), (256, "128x128@2x")):
        name = f"{root}/share/icons/hicolor/{size}x{size}/apps/skiff-gpui.png"
        static[name] = ROOT / "apps/desktop/src-tauri/icons" / (icon + ".png")
    files = binaries | static.keys()
    dirs = {str(p) for name in files for p in Path(name).parents if str(p) != "."}
    seen = set()
    total = 0
    with tarfile.open(folder / (gpui.LINUX + "tar.gz"), "r|gz") as archive:
        for item in archive:
            name = item.name
            total += item.size
            require(name not in seen and not item.pax_headers
                    and ((name in dirs and item.isdir() and item.size == 0)
                         or (name in files and item.type in (b"0", b"\0")))
                    and not item.mode & 0o7000 and 0 <= item.size <= 256 << 20
                    and total <= MAX_SIZE, "Unsafe GPUI Linux archive")
            seen.add(name)
            if name in static:
                require(archive.extractfile(item).read() == static[name].read_bytes(),
                        "Linux package source mismatch")
            if name in binaries:
                data = archive.extractfile(item).read(20)
                require(item.mode & 0o111 and data.startswith(b"\x7fELF\2\1")
                        and data[18:20] == b">\0", "Expected Linux x86_64 binary")
        tail = archive.fileobj.read(65537)
        require(files <= seen and len(tail) <= 65536 and not tail.strip(b"\0"),
                "Incomplete Linux archive or trailing data")


def verify_inputs(component, folder, raw, binaries=None):
    validate_hashes(raw, inputs(component))
    gpui.check_files(folder, set(raw))
    require(all((folder / name).stat().st_size <= MAX_SIZE for name in raw), "Oversized input")
    require(hashes(folder, raw) == raw, "Changed build input")
    if component == "server":
        server_pins(raw)
        server.verify(folder, False)
    else:
        linux_packages(folder)
        mac_inputs.verify(folder / (gpui.MAC + "unsigned.tar"), binaries)


def check_ref(pin):
    sha, tag = pin["sha"], pin["tag"]
    ref = "refs/tags/" + tag
    require(git("rev-parse", "HEAD") == sha == api(REPO + "/git/ref/heads/main")["object"]["sha"]
            and git("rev-parse", ref + "^{commit}") == sha
            and git("rev-parse", ref + "^{tag}") == pin["object"]
            and api(REPO + "/git/ref/tags/" + tag)["object"]["sha"] == pin["object"],
            "Expected the exact upstream main and annotated tag")


def lookup(component, tag):
    if component == "gpui":
        return gpui.releases(False, resume=True)[0]
    found = None
    for page in gpui.release_pages():
        for item in page:
            name = item["tag_name"] or ""
            if name == tag:
                require(found is None, "Duplicate server release")
                found = item
            elif name.startswith("server-v") and not item["draft"]:
                require(gpui.number(name[8:]) < gpui.number(server.VERSION),
                        "Newer server release already published")
    return found


def validate_pin(pin, component, sha):
    require(set(pin) == {"component", "tag", "sha", "object", "id", "notes", "raw"}
            and pin["component"] == component and pin["sha"] == sha
            and pin["tag"] == configure(component, sha)
            and type(pin["id"]) is int and pin["id"] > 0
            and re.fullmatch("[0-9a-f]{40}", pin["object"])
            and re.fullmatch("[0-9a-f]{64}", pin["notes"]), "Invalid release request")
    validate_hashes(pin["raw"], inputs(component))


def validate_release(item, pin, draft=True):
    # A published GPUI release is a normal release and owns GitHub Latest.
    # Drafts and server releases are prereleases.
    lead = pin["component"] == "gpui" and not draft
    require(item and item["id"] == pin["id"] and item["tag_name"] == pin["tag"]
            and item["target_commitish"] == pin["sha"] and item["prerelease"] is not lead
            and item["draft"] is draft and fingerprint((item["body"] or "").replace("\r\n", "\n").strip())
            == pin["notes"], "Wrong release ID, target, notes or flags")
    assets = {}
    for a in item["assets"]:
        name = a["name"]
        require(name not in assets and a["state"] == "uploaded" and 0 < a["size"] <= MAX_SIZE
                and re.fullmatch("sha256:[0-9a-f]{64}", a.get("digest") or "")
                and type(a["id"]) is int and a["id"] > 0, "Invalid release asset")
        if pin["component"] == "gpui" and name in gpui.CARRIED:
            continue
        assets[name] = a["digest"][7:]
    return assets


def release(pin):
    check_ref(pin)
    item = lookup(pin["component"], pin["tag"])
    require(item and item["id"] == pin["id"], "Missing pinned release")
    return api(f'{API}/{pin["id"]}')


def upload(pin, folder, present, expected):
    require(present.items() <= expected.items(), "Unexpected or changed draft assets")
    for name in sorted(expected.keys() - present.keys()):
        require(digest(folder / name) == expected[name], "Upload digest changed")
        checkpoint(f"upload {name}")
        url = f'https://uploads.github.com/{API}/{pin["id"]}/assets?name={name}'
        subprocess.run(["gh", "api", "--silent", "-X", "POST", url, "--input", folder / name,
                        "-H", "Content-Type: application/octet-stream"], check=True)
    require(validate_release(release(pin), pin) == expected, "Incomplete draft upload")


def title(stage, request):
    return "Hybrid " + stage + " " + fingerprint(request)


def receipt(pin, run_id, final):
    # The successful staging job name binds the exact signed bytes to this dispatch.
    require(type(run_id) is int and run_id > 0, "Invalid draft run")
    path = f"{ACTIONS}/runs/{run_id}"
    run = api(path)
    require(run["head_sha"] == pin["sha"] and run["head_branch"] == "main"
            and run["path"] == ".github/workflows/" + WORKFLOW
            and run["event"] == "workflow_dispatch" and run["conclusion"] == "success"
            and run["display_title"] == title("draft", pin), "Wrong draft workflow run")
    validate_hashes(final, outputs(pin["component"]))
    require(all(final[k] == v for k, v in pin["raw"].items() if k in final), "Build changed")
    require(any(j["name"] == "Stage " + fingerprint(final) and j["conclusion"] == "success"
                for j in api(path + "/jobs")["jobs"]), "Signed draft digest mismatch")
