#!/usr/bin/env python3
"""Find dead code, unused dependencies and orphaned files in the workspace.

Checks:
  unused-deps            dependencies no crate code refers to (cargo-machete)
  unused-workspace-deps  [workspace.dependencies] entries no member uses
  unused-exports         pub items nothing references; with --full, per symbol from a rust-analyzer
                         SCIP index, otherwise by name across Rust and Swift sources
  orphan-files           tracked .rs files that no build compiled (reads target/ dep-info) and no
                         compiled file declares as a module, behind a cfg or not
  unused-scripts         files and folders in scripts/ that nothing in the repo mentions
  unused-swift           unused Swift declarations in macos/ (--swift, needs periphery)

Reviewed findings that stay go in .config/deadcode.toml. Exits 1 when anything else is found.

    python3 scripts/deadcode.py [--build] [--full] [--swift]

--full takes a few minutes: it indexes the workspace with rust-analyzer (set RUST_ANALYZER, e.g.
"rustup run 1.98.0 rust-analyzer"; older versions miss method calls).
--swift separately opts into building and scanning macos/ tests.
"""

import argparse
import collections
import csv
import glob
import os
import re
import shlex
import shutil
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
HACK = "rushdino-workspace-hack"
FULL = False
SWIFT = False
DEP_SECTIONS = ("dependencies", "dev-dependencies", "build-dependencies")


def git_files(*patterns):
    out = subprocess.run(["git", "ls-files", *patterns], cwd=ROOT, capture_output=True, text=True, check=True).stdout
    return [line for line in out.splitlines() if line and (ROOT / line).is_file()]


def member_manifests():
    return sorted(glob.glob(str(ROOT / "crates" / "*" / "Cargo.toml")))


def unused_deps():
    if not shutil.which("cargo-machete"):
        return None
    out = subprocess.run(["cargo", "machete"], cwd=ROOT, capture_output=True, text=True).stdout
    found, crate = [], None
    for line in out.splitlines():
        if " -- " in line:
            crate = line.split(" -- ")[0].strip()
        elif line.startswith("\t") and crate and crate != HACK and line.strip() != HACK:
            found.append("%s: %s" % (crate, line.strip()))
    return found


def workspace_dep_names(table):
    names = set()
    for section in DEP_SECTIONS:
        for name, spec in (table.get(section) or {}).items():
            if isinstance(spec, dict) and spec.get("workspace"):
                names.add(name)
    return names


def unused_workspace_deps():
    declared = set(tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"].get("dependencies", {}))
    used = set()
    for manifest in member_manifests():
        table = tomllib.loads(Path(manifest).read_text())
        used |= workspace_dep_names(table)
        for target in (table.get("target") or {}).values():
            used |= workspace_dep_names(target)
    return sorted(declared - used)


PUB_ITEM = re.compile(
    r"^[ \t]*pub(?:\([^)]*\))?\s+(?:async\s+)?(?:unsafe\s+)?(?:const\s+)?(fn|struct|enum|const|static|type|trait|mod)\s+([A-Za-z_][A-Za-z0-9_]*)"
)


def varint(data, i):
    value = shift = 0
    while True:
        byte = data[i]
        i += 1
        value |= (byte & 0x7F) << shift
        shift += 7
        if not byte & 0x80:
            return value, i


def proto_fields(data):
    i = 0
    while i < len(data):
        key, i = varint(data, i)
        wire = key & 7
        if wire == 0:
            value, i = varint(data, i)
        elif wire == 2:
            length, i = varint(data, i)
            value, i = data[i : i + length], i + length
        elif wire == 1:
            value, i = data[i : i + 8], i + 8
        elif wire == 5:
            value, i = data[i : i + 4], i + 4
        else:
            raise ValueError("unsupported wire type %d" % wire)
        yield key >> 3, value


def semantic_unused_exports():
    index = ROOT / "target" / "deadcode" / "index.scip"
    index.parent.mkdir(parents=True, exist_ok=True)
    command = shlex.split(os.environ.get("RUST_ANALYZER", "rust-analyzer"))
    subprocess.run(command + ["scip", ".", "--output", str(index)], cwd=ROOT, check=True, capture_output=True)
    definitions, used = {}, set()
    for field, document in proto_fields(index.read_bytes()):
        if field != 2:
            continue
        path, occurrences = None, []
        for sub, value in proto_fields(document):
            if sub == 1:
                path = value.decode()
            elif sub == 2:
                symbol, roles, line = None, 0, None
                for occ_field, occ_value in proto_fields(value):
                    if occ_field == 1:
                        line = varint(occ_value, 0)[0]
                    elif occ_field == 2:
                        symbol = occ_value.decode()
                    elif occ_field == 3:
                        roles = occ_value
                occurrences.append((symbol, roles, line))
        lines = None
        for symbol, roles, line in occurrences:
            if not roles & 1:
                used.add(symbol)
            elif path.startswith("crates/") and not path.startswith("crates/workspace-hack/"):
                lines = lines or (ROOT / path).read_text(errors="ignore").splitlines()
                match = PUB_ITEM.match(lines[line]) if line < len(lines) else None
                if match and match.group(1) != "mod" and match.group(2) != "main":
                    definitions[symbol] = (path, line + 1, match.group(1), match.group(2))
    sources = "\n".join((ROOT / f).read_text(errors="ignore") for f in git_files("crates/*.rs"))
    found = []
    for symbol, (path, line, kind, name) in sorted(definitions.items(), key=lambda item: item[1]):
        in_format_string = re.search(r"\{%s[}:]" % re.escape(name), sources)
        if symbol not in used and not in_format_string:
            found.append("%s:%d %s %s" % (path, line, kind, name))
    return found


def unused_swift():
    periphery = shutil.which("periphery")
    if not SWIFT or not periphery:
        return None
    macos = ROOT / "macos"
    subprocess.run(["swift", "build", "--build-tests", "--quiet"], cwd=macos, check=True)
    out = subprocess.run(
        [periphery, "scan", "--skip-build", "--index-store-path", ".build/debug/index/store", "--quiet",
         "--retain-assign-only-properties", "--retain-codable-properties",
         "--disable-redundant-public-analysis", "--format", "csv"],
        cwd=macos, capture_output=True, text=True, check=True,
    ).stdout
    found = []
    for row in list(csv.reader(out.splitlines()))[1:]:
        kind, name, location = row[0], row[1], row[6]
        file_path, line = location.rsplit(":", 2)[0], location.rsplit(":", 2)[1]
        found.append("%s:%s %s %s" % (os.path.relpath(file_path, ROOT), line, kind, name))
    return found


def unused_exports():
    if FULL:
        return semantic_unused_exports()
    sources = git_files("crates/*.rs", "macos/*.swift")
    texts = {path: (ROOT / path).read_text(errors="ignore") for path in sources}
    tokens = collections.Counter(re.findall(r"[A-Za-z_][A-Za-z0-9_]*", "\n".join(texts.values())))
    item = re.compile(
        r"^[ \t]*pub(?:\([^)]*\))?\s+(?:async\s+)?(?:const\s+)?(fn|struct|enum|const|static|type|trait|mod)\s+([A-Za-z_][A-Za-z0-9_]*)",
        re.M,
    )
    found = []
    for path, text in texts.items():
        if not path.endswith(".rs") or path.startswith("crates/workspace-hack/"):
            continue
        # Items inside raw strings are test fixtures, not definitions; blank them, keeping lines.
        text = RAW_STRING.sub(lambda m: re.sub(r"[^\n]", " ", m.group(0)), text)
        for match in item.finditer(text):
            kind, name = match.groups()
            if name not in ("main", "new", "default") and tokens[name] == 1:
                found.append("%s:%d %s %s" % (path, text.count("\n", 0, match.start()) + 1, kind, name))
    return found


RAW_STRING = re.compile(r'\br(#+)".*?"\1', re.S)
MOD_DECL = re.compile(r'^[ \t]*(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;', re.M)
PATH_ATTR = re.compile(r'#\[path\s*=\s*"([^"]+)"\]\s*$')
MOD_RS_NAMES = ("mod.rs", "lib.rs", "main.rs", "build.rs")
CRATE_ROOT_DIRS = ("tests", "benches", "examples", "bin")


def declared_modules(path):
    """Files that `mod name;` declarations in `path` load, whatever cfg gates them."""
    source = Path(path)
    text = RAW_STRING.sub("", (ROOT / source).read_text(errors="ignore"))
    text = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    text = re.sub(r"//[^\n]*", "", text)
    owns_dir = source.name in MOD_RS_NAMES or source.parent.name in CRATE_ROOT_DIRS
    base = source.parent if owns_dir else source.parent / source.stem
    for match in MOD_DECL.finditer(text):
        name = match.group(1)
        attrs = text[: match.start()].rstrip().splitlines()[-4:]
        explicit = next((m.group(1) for m in map(PATH_ATTR.search, reversed(attrs)) if m), None)
        if explicit:
            yield os.path.normpath(source.parent / explicit)
        else:
            yield str(base / (name + ".rs"))
            yield str(base / name / "mod.rs")


def orphan_files():
    dep_info = glob.glob(str(ROOT / "target" / "**" / "*.d"), recursive=True)
    if not dep_info:
        return None
    compiled = set()
    for path in dep_info:
        for token in re.split(r"(?<!\\)\s+", Path(path).read_text(errors="ignore").replace(":", " ")):
            if token.endswith(".rs"):
                token = os.path.relpath(token, ROOT) if os.path.isabs(token) else token
                compiled.add(os.path.normpath(token))
    tracked = set(git_files("crates/*.rs"))
    # A module behind a cfg this build did not enable (another OS, a feature) is still part of a
    # module tree the build compiled: follow `mod` declarations out from the compiled files.
    reached, pending = set(), [p for p in tracked if p in compiled]
    while pending:
        path = pending.pop()
        if path in reached:
            continue
        reached.add(path)
        pending.extend(p for p in declared_modules(path) if p in tracked and p not in reached)
    return sorted(tracked - reached)


def unused_scripts():
    entries = sorted({"/".join(Path(p).parts[:2]) for p in git_files("scripts")})
    found = []
    for entry in entries:
        needle = Path(entry).name if Path(entry).suffix else entry
        hits = subprocess.run(
            ["git", "grep", "-l", "-F", needle, "--", ".", ":!%s" % entry, ":!Cargo.lock", ":!.config/deadcode.toml"],
            cwd=ROOT,
            capture_output=True,
            text=True,
        ).stdout.split()
        if not hits:
            found.append(entry)
    return found


CHECKS = {
    "unused-deps": unused_deps,
    "unused-workspace-deps": unused_workspace_deps,
    "unused-exports": unused_exports,
    "orphan-files": orphan_files,
    "unused-scripts": unused_scripts,
    "unused-swift": unused_swift,
}

SKIPPED = {
    "unused-deps": "cargo-machete not installed: cargo install --locked cargo-machete",
    "orphan-files": "no dep-info in target/: build first or pass --build",
    "unused-swift": "needs --swift and periphery (https://github.com/peripheryapp/periphery/releases/tag/3.8.0)",
}


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--build", action="store_true", help="run cargo check --workspace --all-targets first")
    parser.add_argument("--full", action="store_true", help="add the Rust semantic reference check")
    parser.add_argument("--swift", action="store_true", help="build and scan macOS Swift tests with periphery")
    args = parser.parse_args()
    global FULL, SWIFT
    FULL = args.full
    SWIFT = args.swift

    if args.build:
        subprocess.run(["cargo", "check", "--workspace", "--all-targets", "--quiet"], cwd=ROOT, check=True)

    config = ROOT / ".config" / "deadcode.toml"
    ignored = set(tomllib.loads(config.read_text()).get("ignore", [])) if config.exists() else set()
    new_findings, used_ignores, ran = 0, set(), set()
    for name, check in CHECKS.items():
        result = check()
        if result is not None:
            ran.add(name)
        if result is None:
            print("%s: skipped (%s)" % (name, SKIPPED[name]))
            continue
        fresh = []
        for finding in result:
            key = "%s:%s" % (name, re.sub(r":\d+ ", " ", finding) if name in ("unused-exports", "unused-swift") else finding)
            if key in ignored:
                used_ignores.add(key)
            else:
                fresh.append(finding)
        print("%s: %d" % (name, len(fresh)))
        for finding in fresh:
            print("  " + finding)
        new_findings += len(fresh)
    stale = sorted(key for key in ignored - used_ignores if key.split(":", 1)[0] in ran)
    for key in stale:
        print("stale ignore in .config/deadcode.toml: %s" % key)
    sys.exit(1 if new_findings or stale else 0)


if __name__ == "__main__":
    main()
