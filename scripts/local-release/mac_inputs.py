"""Canonical Mac build input. Read four fixed USTAR records, never extract paths."""
from pathlib import Path
import struct
import sys
import tarfile

PROGRAMS = ("skiff-gpui", "skiff", "skiffd", "skiff-host")
LIMIT = 256 << 20


def require(ok):
    if not ok:
        raise SystemExit("Invalid unsigned GPUI Mac input")


def check_binary(data):
    require(32 <= len(data) <= LIMIT)
    magic, cpu, _, kind, count, size = struct.unpack_from("<6I", data)
    require((magic, cpu, kind) == (0xfeedfacf, 0x100000c, 2))  # thin arm64 MH_EXECUTE
    end = 32 + size
    require(0 < count <= 4096 and end <= len(data))
    offset = 32
    entry = False
    for _ in range(count):
        require(offset + 8 <= end)
        cmd, length = struct.unpack_from("<II", data, offset)
        require(length >= 8 and length % 8 == 0 and offset + length <= end)
        require(cmd != 0x1d)  # LC_CODE_SIGNATURE
        if cmd == 0x80000028:  # LC_MAIN
            require(not entry and length == 24)
            require(end <= struct.unpack_from("<Q", data, offset + 8)[0] < len(data))
            entry = True
        offset += length
    require(offset == end and entry)


def header(name, size):
    item = tarfile.TarInfo(name)
    item.mode, item.size = 0o755, size
    return item.tobuf(tarfile.USTAR_FORMAT)


def pack(folder, archive):
    require({p.name for p in folder.iterdir()} == set(PROGRAMS))
    with archive.open("xb") as stream:
        for name in PROGRAMS:
            path = folder / name
            require(not path.is_symlink() and path.is_file() and path.stat().st_size <= LIMIT)
            data = path.read_bytes()
            check_binary(data)
            stream.write(header(name, len(data)))
            stream.write(data)
            stream.write(bytes(-len(data) % 512))
        stream.write(bytes(1024))


def verify(archive, destination=None):
    if destination:
        destination.mkdir()
    with archive.open("rb") as stream:
        for name in PROGRAMS:
            block = stream.read(512)
            require(len(block) == 512)
            size = int(block[124:135], 8)
            require(0 < size <= LIMIT and block == header(name, size))
            data = stream.read(size)
            require(len(data) == size and stream.read(-size % 512) == bytes(-size % 512))
            check_binary(data)
            if destination:
                path = destination / name
                with path.open("xb") as binary:
                    binary.write(data)
                path.chmod(0o755)
        require(stream.read(1025) == bytes(1024))


if __name__ == "__main__":
    pack(Path(sys.argv[1]), Path(sys.argv[2]))
