#!/usr/bin/env python3
"""Reject unclassified desktop I/O at the Host boundary.

Host-owned data must reach the selected Host through its contract. The small
local policy lists only desktop-owned operations (window, client settings,
local applications and SSH setup), each with a reason. It is not a legacy
hash allowlist: a new direct I/O user must be classified or moved first.
"""
import argparse
import hashlib
import json
import posixpath
from pathlib import Path
import re
import sys

try:
    import tomllib
except ModuleNotFoundError:
    sys.exit("host-boundary check needs Python 3.11 or newer (tomllib): run it with python3.11+ or "
             "`uv run --no-project --python 3.12 scripts/host-boundary/check.py`")

ROOT = Path(__file__).resolve().parents[2]
POLICY = Path(__file__).with_name("local.toml")
# These are module/operation identifiers, not substrings of comments or strings.
RUST_IO = {"fs", "process", "net", "env", "dirs", "libc", "include", "include_str", "include_bytes", "exists", "is_file", "is_dir", "metadata", "canonicalize", "read_dir", "read_to_string", "app_config_dir", "home_dir"}
RUST_HOST = {"skiff_core", "config", "ledger", "skipper", "agent_folder", "skiff_agent"}
JS_IO = {"invoke", "fetch", "XMLHttpRequest", "WebSocket", "require", "Deno", "Bun"}


def regex_can_start(lexed):
    # A run of ! operators preserves whether an operand was expected before
    # it: !/regex/ is prefix negation, but value! / divisor is TS postfix
    # non-null assertion followed by division. Comments are already skipped.
    i = len(lexed) - 1
    while i >= 0 and lexed[i] == ("punct", "!"):
        i -= 1
    return i < 0 or lexed[i][1] in {
        "(", "[", "{", "=", ":", ",", ";", "?", "&", "|", ">", "return", "throw",
    }


def regex_end(source, start):
    """Only consume a closed, single-line regex; otherwise keep scanning code."""
    i, character_class = start + 1, False
    while i < len(source):
        if source[i] in "\r\n\u2028\u2029": return None
        if source[i] == "\\":
            if i + 1 == len(source) or source[i + 1] in "\r\n\u2028\u2029": return None
            i += 2
            continue
        if source[i] == "[": character_class = True
        elif source[i] == "]": character_class = False
        elif source[i] == "/" and not character_class: return i + 1
        i += 1
    return None


# Match at the cursor without copying the rest of a large source file per token.
WORD = re.compile(r"[A-Za-z_][A-Za-z_0-9]*")
RAW = re.compile(r'r(#+)?"')
CHAR = re.compile(r"'(?:\\.|[^'\\])'")


def tokens(source, rust=False, _expression=False):
    """Keep string import specifiers; skip comments, including nested Rust ones."""
    out, i = [], 0
    braces = 0
    while i < len(source):
        if source[i].isspace():
            i += 1
        elif source.startswith("//", i):
            end = source.find("\n", i)
            i = len(source) if end < 0 else end + 1
        elif source.startswith("/*", i):
            depth, i = 1, i + 2
            while depth and i < len(source):
                if source.startswith("/*", i): depth, i = depth + 1, i + 2
                elif source.startswith("*/", i): depth, i = depth - 1, i + 2
                else: i += 1
        else:
            raw = RAW.match(source, i) if rust else None
            if raw:
                start = i + len(raw[0])
                end = source.find('"' + (raw[1] or ''), start)
                i = len(source) if end < 0 else end + 1 + len(raw[1] or '')
                out.append(("string", source[start:end]))
            elif (_expression and source[i] == "/" and regex_can_start(out)
                  and (end := regex_end(source, i)) is not None):
                # Regex braces/backticks are inert, but a failed regex guess
                # must never swallow the rest of an interpolation or file.
                i = end
                out.append(("regex", ""))
            elif not rust and source[i] == "`":
                # Literal chunks are inert; ${...} is executable code, including
                # nested templates, strings, comments and object/block braces.
                i += 1
                start = i
                while i < len(source) and source[i] != "`":
                    if source[i] == "\\":
                        i += 2
                    elif source.startswith("${", i):
                        out.append(("string", source[start:i]))
                        nested, consumed = tokens(source[i + 2:], _expression=True)
                        out.extend(nested)
                        i += 2 + consumed
                        start = i
                    else:
                        i += 1
                out.append(("string", source[start:i]))
                i += 1
            elif source[i] in '\"\'`' and not (rust and source[i] == "'" and not CHAR.match(source, i)):
                quote, start = source[i], i + 1
                i += 1
                while i < len(source) and source[i] != quote:
                    i += 2 if source[i] == "\\" else 1
                out.append(("string", source[start:i]))
                i += 1
            else:
                word = WORD.match(source, i)
                if word:
                    out.append(("word", word[0])); i += len(word[0])
                else:
                    if _expression:
                        if source[i] == "}" and braces == 0:
                            return out, i + 1
                        if source[i] == "{": braces += 1
                        elif source[i] == "}": braces -= 1
                    out.append(("punct", source[i])); i += 1
    return (out, i) if _expression else out


def risks(source, suffix):
    return token_risks(tokens(source, rust=suffix == ".rs"), suffix)


def token_risks(ts, suffix):
    found = set()
    for i, (kind, value) in enumerate(ts):
        if suffix == ".rs" and kind == "word":
            if value not in RUST_HOST and value not in RUST_IO and value != "skiff_client":
                continue
            # Keep the operation when a path names it. A local read does
            # not grant every other fs operation in a classified module.
            if (i + 3 < len(ts) and ts[i + 1:i + 3] == [("punct", ":"), ("punct", ":")]
                    and ts[i + 3][0] == "word"):
                member = ts[i + 3][1]
                if value == "skiff_client" and member == "host":
                    continue
                if value in {"skiff_core", "skiff_client", "fs", "net", "process", "env"}:
                    value += "::" + member
            found.add(value)
        elif suffix != ".rs":
            if kind == "word" and value in JS_IO:
                found.add(value)
            if kind == "string" and (value.startswith(("@tauri-apps/", "node:", "fs", "child_process"))
                                     or value.endswith(("/platform/os", "/platform/fileActions"))):
                found.add(value)
    return sorted(found)


def rust_modules(lexed):
    modules = {}
    for file, ts in lexed.items():
        if file.suffix != ".rs": continue
        name = file.parent.name if file.stem == "mod" else file.stem
        if name not in {"lib", "main"}:
            modules.setdefault(name, set()).add(file)
        # Inline modules can re-export adapters just like file modules.
        for i in range(len(ts) - 2):
            if ts[i] == ("word", "mod") and ts[i + 2] == ("punct", "{"):
                modules.setdefault(ts[i + 1][1], set()).add(file)
    return modules


def local_edges(file, lexed, files, modules):
    """Conservative module-level edges, not symbol/type resolution.

    Follow literal TS paths (including barrels) and Rust local module names,
    including qualified/grouped uses and re-exports. Module declarations alone
    do not make their parent a caller. Ambiguous Rust names over-report safely.
    """
    edges = set()
    if file.suffix != ".rs":
        for kind, value in lexed:
            if kind != "string" or not value.startswith("."): continue
            path = Path(posixpath.normpath(str(file.parent / value)))
            candidates = [path]
            # Bundler resolution permits explicit .ts and emitted .js imports.
            base = path.with_suffix("") if path.suffix in {".js", ".jsx", ".mjs", ".cjs"} else path
            candidates += [Path(str(base) + ext) for ext in (".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs")]
            candidates += [path / ("index" + ext) for ext in (".ts", ".tsx", ".js", ".jsx")]
            edges.update(p for p in candidates if p in files)
    else:
        for i, (kind, value) in enumerate(lexed):
            if kind != "word": continue
            if i and lexed[i - 1] == ("word", "mod"): continue
            edges.update(modules.get(value, ()))
            # Root-level symbol re-exports need the crate root as their provider.
            if value in {"crate", "self", "super"} and [v for _, v in lexed[i + 1:i + 3]] == [":", ":"]:
                # Conservatively include ancestor modules too: a symbol may be
                # re-exported under the same name as a file module.
                edges.update(p for p in files if p.suffix == ".rs" and
                             (p.name == "lib.rs" or p.parent in file.parents and
                              p.name == "mod.rs"))
    return edges - {file}


def source_inventory(root, folders):
    result, sources = {}, {}
    for folder in folders:
        for file in sorted((root / folder).rglob("*")):
            if file.suffix in {".rs", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs"}:
                sources[file.relative_to(root)] = file.read_text()
    lexed = {p: tokens(source, rust=p.suffix == ".rs") for p, source in sources.items()}
    reasons = {p: token_risks(ts, p.suffix) for p, ts in lexed.items()}
    modules = rust_modules(lexed)
    edges = {p: local_edges(p, ts, sources, modules) for p, ts in lexed.items()}
    flagged = {p for p, found in reasons.items() if found}
    while True:
        expanded = flagged | {p for p, deps in edges.items() if deps & flagged}
        if expanded == flagged: break
        flagged = expanded
    for file in sorted(flagged):
        providers = sorted(str(p) for p in edges[file] & flagged)
        result[str(file)] = {
            "sha256": hashlib.sha256((root / file).read_bytes()).hexdigest(),
            "reasons": reasons[file] or ["local provider: " + p for p in providers],
        }
    return result


def inventory(root):
    # Rust module names and re-exports resolve within one client crate.
    result = source_inventory(root, ["apps/desktop/src", "apps/desktop/src-tauri/src"])
    manifests = ["apps/desktop/src-tauri/Cargo.toml", "apps/desktop/package.json"]
    if (root / "apps/gpui").is_dir():
        result.update(source_inventory(root, ["apps/gpui/src"]))
        manifests.extend(["apps/gpui/Cargo.toml", "apps/gpui/Cargo.lock"])
    for name in manifests:
        result[name] = {"sha256": hashlib.sha256((root / name).read_bytes()).hexdigest(), "reasons": ["dependency surface"]}
    return result


def compare(actual, policy):
    # The dictionary form is retained for the scanner's historical unit tests.
    if policy and all(isinstance(v, dict) and "sha256" in v for v in policy.values()):
        errors = []
        for file, entry in actual.items():
            old = policy.get(file)
            if old is None or old["sha256"] != entry["sha256"]:
                errors.append(f"{file}: changed boundary access")
        return errors + [f"{file}: obsolete exemption" for file in policy.keys() - actual.keys()]
    errors = []
    for file, entry in actual.items():
        if entry["reasons"][0].startswith("local provider:") or entry["reasons"] == ["dependency surface"]:
            continue
        reason = policy.get(file)
        if isinstance(reason, dict):
            # A model reference such as skiff_core::session must not also
            # authorize a new filesystem, process or network dependency.
            extra = set(entry["reasons"]) - set(reason["access"].split())
            if extra:
                errors.append(f"{file}: unclassified local access ({', '.join(sorted(extra))})")
            reason = reason["reason"]
        if not reason:
            errors.append(f"{file}: unclassified local access ({', '.join(entry['reasons'])}); move Host data through HostConnection or add a one-line client-owned reason to local.toml")
    for file in policy.keys() - actual.keys():
        errors.append(f"{file}: obsolete local policy; remove it from local.toml")
    return errors


def refresh(baseline, actual, files):
    """Legacy helper retained for scanner test fixtures, not used by CI."""
    for file in files:
        if file not in baseline or file not in actual:
            raise SystemExit(f"{file}: no legacy entry to refresh")
    updated = dict(baseline)
    for file in files:
        updated[file] = {**baseline[file], "sha256": actual[file]["sha256"], "reasons": actual[file]["reasons"]}
    return updated


def local_policy(root):
    return tomllib.loads((root / POLICY.relative_to(ROOT)).read_text()).get("local", {})


def gpui_dependency_errors(root):
    # Check direct dependencies only. Transitive I/O crates are expected in GPUI.
    folder = root / "apps/gpui"
    manifest = tomllib.loads((folder / "Cargo.toml").read_text())
    lock = tomllib.loads((folder / "Cargo.lock").read_text())
    declared = set()
    for section in [manifest, *manifest.get("target", {}).values()]:
        for kind in ("dependencies", "build-dependencies", "dev-dependencies"):
            for name, spec in section.get(kind, {}).items():
                declared.add(spec.get("package", name) if isinstance(spec, dict) else name)
    clients = [p for p in lock["package"] if p["name"] == "skiff-gpui"]
    if len(clients) != 1 or manifest["package"]["name"] != "skiff-gpui":
        return ["apps/gpui: expected one skiff-gpui package in Cargo.toml and Cargo.lock"]
    locked = {dep.split()[0] for dep in clients[0].get("dependencies", [])}
    errors = []
    if declared != locked:
        errors.append(f"apps/gpui: Cargo.toml and Cargo.lock disagree on {sorted(declared ^ locked)}")
    for name in (declared | locked) - {"skiff-core", "skiff-client", "skiff-host-api"}:
        if name.startswith("skiff"):
            errors.append(f"apps/gpui: unclassified direct Skiff dependency: {name}")
    return errors


def api_errors(root):
    manifest = tomllib.loads((root / "crates/skiff-host-api/Cargo.toml").read_text())
    errors = []
    if manifest.get("dependencies", {}) != {"serde": {"workspace": True}, "base64": {"workspace": True}} or manifest.get("build-dependencies") or manifest.get("target"):
        errors.append("skiff-host-api: runtime dependencies must remain only serde/base64, with no build/target dependencies")
    for source in (root / "crates/skiff-host-api/src").rglob("*.rs"):
        forbidden = set(risks(source.read_text(), ".rs"))
        if forbidden: errors.append(f"{source}: I/O/application dependency in contract crate: {sorted(forbidden)}")
    return errors


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.parse_args()
    actual = inventory(ROOT)
    policy = local_policy(ROOT)
    errors = compare(actual, policy) + gpui_dependency_errors(ROOT) + api_errors(ROOT)
    if errors:
        print("\n".join(errors)); return 1
    print(f"Host boundary passed: Classic and GPUI; {len(policy)} classified files; Host API dependencies remain I/O-free")
    return 0

if __name__ == "__main__":
    raise SystemExit(main())
