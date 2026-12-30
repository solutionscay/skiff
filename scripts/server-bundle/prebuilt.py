"""Validate prebuilt server archives and append signatures to a fresh draft."""
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import tomllib

HERE = Path(__file__).resolve().parent
PIN = tomllib.loads((HERE / "prebuilt.toml").read_text())
TAG, COMMIT = PIN["tag"], PIN["commit"]
VERSION = TAG.removeprefix("server-v")
HOST = Path("crates/skiff-client/src/host")
KEY = HOST / "server-bundle.pub"
REPO = "solutionscay/skiff"
API = f"repos/{REPO}/releases"
TARGETS = {"linux": "unknown-linux-musl", "macos": "apple-darwin"}
BUNDLES = {
    f"skiff-server-{VERSION}-{system}-{arch}.tar.gz": (system, arch)
    for system in TARGETS for arch in ("aarch64", "x86_64")
}


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def unique(pairs):
    require(len(dict(pairs)) == len(pairs), "Duplicate manifest key")
    return dict(pairs)


def archive(path, system, arch):
    root = path.name.removesuffix(".tar.gz")
    dirs = {root}
    files = {"skiff", "skiff-host", "skiffd", "install.sh"}
    if system == "linux":
        dirs.add(root + "/systemd")
        files.update({"systemd/skiffd.service", "systemd/skiff-host.service"})
    names = {f"{root}/{name}" for name in files | {"manifest.json"}}
    metadata = set()
    if system == "macos":
        metadata = {"._" + root} | {name.replace("/", "/._") for name in names}
    seen, hashes = set(), {}
    with tarfile.open(path, "r|gz") as tar:
        for member in tar:
            name = member.name
            require(name not in seen and not member.mode & 0o7000, "Duplicate or unsafe mode")
            seen.add(name)
            require(set(member.pax_headers) <= {
                "mtime", "LIBARCHIVE.xattr.com.apple.provenance",
                "SCHILY.xattr.com.apple.provenance",
            }, "Unexpected extended header")
            if name in dirs:
                require(member.isdir() and member.size == 0, "Invalid directory")
                continue
            require(name in names | metadata and member.type in (b"0", b"\0")
                    and 0 < member.size <= 128 << 20, "Unexpected archive entry")
            data = tar.extractfile(member).read()
            if name in metadata:
                require(len(data) <= 65536 and data.startswith(b"\x00\x05\x16\x07"),
                        "Invalid AppleDouble file")
            elif name == root + "/manifest.json":
                manifest = json.loads(data, object_pairs_hook=unique)
            else:
                relative = name[len(root) + 1:]
                hashes[relative] = digest(data)
                if relative == "install.sh":
                    require(data == (HOST / "server.sh").read_bytes(), "Installer source mismatch")
                elif relative.startswith("systemd/"):
                    require(data == (HERE / relative).read_bytes(), "Unit mismatch")
                else:
                    require(member.mode & 0o111, "Missing executable mode")
                    if system == "linux":
                        machine = 183 if arch == "aarch64" else 62
                        require(data.startswith(b"\x7fELF\2\1") and
                                int.from_bytes(data[18:20], "little") == machine,
                                "Unexpected server ELF architecture")
                    else:
                        cpu = 0x100000c if arch == "aarch64" else 0x1000007
                        require(data.startswith(b"\xcf\xfa\xed\xfe") and
                                int.from_bytes(data[4:8], "little") == cpu and
                                int.from_bytes(data[12:16], "little") == 2,
                                "Expected a thin server Mach-O executable")
        tail = tar.fileobj.read(65537)
        require(len(tail) <= 65536 and not tail.strip(b"\0"), "Trailing archive content")
    require(names | dirs <= seen, "Incomplete archive")
    require(manifest == dict(name="skiff-server", version=VERSION, server_version=VERSION,
                             protocol=PIN["protocol"], os=system, arch=arch,
                             target=f"{arch}-{TARGETS[system]}", commit=COMMIT[:12],
                             build=COMMIT[:12], files=hashes)
            and type(manifest["protocol"]) is int, "Manifest mismatch")


def verify(directory, signed):
    sums = ""
    for name, (system, arch) in BUNDLES.items():
        path = directory / name
        sha = PIN["sha256"][system + "-" + arch]
        require(digest(path.read_bytes()) == sha, "Archive hash mismatch")
        archive(path, system, arch)
        sums += f"{sha}  {name}\n"
    expected = set(BUNDLES)
    if signed:
        expected.add("SHA256SUMS")
        for name in sorted(expected):
            sig = name + ".minisig"
            expected.add(sig)
            subprocess.run([os.environ["MINISIGN"], "-V", "-q", "-p", KEY,
                            "-m", directory / name, "-x", directory / sig], check=True)
            require((directory / sig).read_text().splitlines()[2] == "trusted comment: file:" + name,
                    "Incorrect signed filename")
        expected.update({"install.sh", "skiff-server.pub"})
        public = KEY.read_text().splitlines()[1]
        require((directory / "skiff-server.pub").read_text().splitlines()[1:] == [public],
                "Public key mismatch")
        require((directory / "SHA256SUMS").read_bytes() == sums.encode(), "Checksum list mismatch")
        template = (HOST / "server.sh").read_text()
        for field, value in dict(release=VERSION, release_tag=TAG, server_release=VERSION,
                                 sums=sums, pubkey=public).items():
            marker = f"\n{field}=''\n"
            require(template.count(marker) == 1, "Missing installer field")
            template = template.replace(marker, f"\n{field}='{value}'\n")
        require((directory / "install.sh").read_bytes() == template.encode(), "Installer mismatch")
    require({p.name for p in directory.iterdir()} == expected, "Unexpected local assets")
    return expected


def refs():
    require(re.fullmatch(r"server-v\d+\.\d+\.\d+", TAG) and re.fullmatch("[0-9a-f]{40}", COMMIT),
            "Invalid release pin")
    tag = "refs/tags/" + TAG
    remote = subprocess.check_output(["git", "ls-remote", "origin", "refs/heads/main",
                                      tag, tag + "^{}"], text=True)
    require(dict(line.split()[::-1] for line in remote.splitlines()) == {
        "refs/heads/main": os.environ["GITHUB_SHA"], tag: PIN["tag_object"], tag + "^{}": COMMIT,
    }, "Main or tag changed")
    subprocess.run(["git", "merge-base", "--is-ancestor", COMMIT, "HEAD"], check=True)
    subprocess.run(["git", "diff", "--exit-code", "--quiet", COMMIT, "HEAD", "--",
                    HOST / "server.sh", KEY, "crates/skiff-core/Cargo.toml",
                    "crates/skiffd/Cargo.toml", "crates/skiff-core/src/lib.rs"], check=True)
    for crate in ("skiffd", "skiff-core"):
        cargo = tomllib.loads(Path(f"crates/{crate}/Cargo.toml").read_text())
        require(cargo["package"]["version"] == VERSION, "Version mismatch")
    protocol = f'pub const PROTOCOL: u32 = {PIN["protocol"]};'
    require(protocol in Path("crates/skiff-core/src/lib.rs").read_text().splitlines(),
            "Protocol mismatch")


def draft(release_id, expected):
    release = json.loads(subprocess.check_output(["gh", "api", f"{API}/{release_id}"]))
    require(release["draft"] and release["prerelease"] and release["tag_name"] == TAG
            and release["target_commitish"] == COMMIT, "Wrong draft")
    assets = release["assets"]
    require(len(assets) == len(expected) and {a["name"] for a in assets} == expected
            and all(a["state"] == "uploaded" and 0 < a["size"] <= 128 << 20 for a in assets),
            "Unexpected draft assets")
    return assets


def main():
    mode, folder = sys.argv[1:]
    directory = Path(folder)
    if mode in ("raw", "signed"):
        verify(directory, mode == "signed")
        return
    require(mode in ("fetch", "append"), "Unknown mode")
    release_id = os.environ["DRAFT_ID"]
    require(re.fullmatch("[1-9][0-9]*", release_id), "Invalid draft ID")
    refs()
    original = draft(release_id, set(BUNDLES))
    if mode == "fetch":
        directory.mkdir()
        for asset in original:
            with (directory / asset["name"]).open("xb") as output:
                subprocess.run(["gh", "api", f'{API}/assets/{asset["id"]}',
                                "-H", "Accept: application/octet-stream"], stdout=output, check=True)
        verify(directory, False)
    else:
        expected = verify(directory, True)
        for asset in original:
            require(asset["digest"] == "sha256:" + digest((directory / asset["name"]).read_bytes()),
                    "Draft archive changed")
        url = f"https://uploads.github.com/{API}/{release_id}/assets"
        for name in sorted(expected - BUNDLES.keys()):
            subprocess.run(["gh", "api", "--silent", "-X", "POST", f"{url}?name={name}", "--input",
                            directory / name, "-H", "Content-Type: application/octet-stream"],
                           check=True)
        for asset in draft(release_id, expected):
            require(asset["digest"] == "sha256:" + digest((directory / asset["name"]).read_bytes()),
                    "Draft asset mismatch")


if __name__ == "__main__":
    main()
