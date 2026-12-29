"""Read the GPUI verification key from this checkout."""

import base64
from pathlib import Path

KEY = Path(__file__).resolve().parents[2] / "apps/gpui/updater.pub"


def public_key():
    try:
        encoded = KEY.read_bytes().removesuffix(b"\n").removesuffix(b"\r")
        raw = base64.b64decode(encoded, validate=True)
    except OSError:
        raise SystemExit("Cannot read apps/gpui/updater.pub") from None
    except ValueError:
        raw = b""
    if len(raw) != 32 or base64.b64encode(raw) != encoded:
        raise SystemExit("Expected a standard base64 Ed25519 public key in apps/gpui/updater.pub")
    return encoded.decode("ascii")


if __name__ == "__main__":
    print(public_key())
