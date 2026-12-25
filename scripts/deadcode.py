#!/usr/bin/env python3
"""Find dead code, unused dependencies and orphaned files in the workspace.

Checks:
  unused-deps            dependencies no crate code refers to (cargo-machete)
  unused-workspace-deps  [workspace.dependencies] entries no member uses
  unused-exports         pub items nothing references; with --full, per symbol from a rust-analyzer
                         SCIP index, otherwise by name across Rust sources
  orphan-files           tracked .rs files that no build compiled (reads target/ dep-info) and no
                         compiled file or declared Cargo target reaches, including gated targets
  unused-scripts         files and folders in scripts/ that nothing in the repo mentions

Reviewed findings that stay go in .config/deadcode.toml. Exits 1 when anything else is found.

    python3 scripts/deadcode.py [--build] [--full [--fresh]]

--full uses the pinned rust-analyzer and rust-src (rustup component add rust-analyzer rust-src).
Root and desktop cache symbols independently under target/deadcode. Use --fresh after changing
external build inputs. A custom RUST_ANALYZER command bypasses the cache.
"""

import argparse
import ast
import collections
import csv
import glob
import hashlib
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import time
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
HACK = "rushdino-workspace-hack"
FULL = False
FRESH = False
DEP_SECTIONS = ("dependencies", "dev-dependencies", "build-dependencies")


def git_files(*patterns, include_untracked=False):
    flags = ["--cached", "--others", "--exclude-standard"] if include_untracked else []
    out = subprocess.run(["git", "ls-files", "-z", *flags, "--", *patterns], cwd=ROOT,
                         capture_output=True, text=True, check=True).stdout
    return [p for p in out.split("\0") if p and not (ROOT / p).is_symlink() and (ROOT / p).is_file()]


def member_manifests():
    return sorted(glob.glob(str(ROOT / "crates" / "*" / "Cargo.toml")))


def unused_deps():
    if not shutil.which("cargo-machete"):
        return None
    result = subprocess.run(["cargo", "machete"], cwd=ROOT, capture_output=True, text=True)
    if result.returncode not in (0, 1) or "error when handling " in result.stdout + result.stderr:
        raise RuntimeError("cargo machete failed: %s" % (result.stderr.strip() or result.stdout.strip()))
    found, crate = [], None
    for line in result.stdout.splitlines():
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


def workspaces():
    yield ROOT
    desktop = ROOT / "crates/desktop"
    if (desktop / "Cargo.toml").is_file():
        yield desktop


def local_crates(workspace):
    """Follow local Cargo paths, including indirect dependencies shared with the server."""
    pending = [workspace]
    seen = set()
    while pending:
        directory = pending.pop()
        if directory in seen or not directory.is_relative_to(ROOT / "crates"):
            continue
        seen.add(directory)
        yield directory.relative_to(ROOT).as_posix()
        manifest = tomllib.loads((directory / "Cargo.toml").read_text())
        for table in (manifest, *manifest.get("target", {}).values()):
            for section in DEP_SECTIONS:
                for spec in table.get(section, {}).values():
                    if isinstance(spec, dict) and "path" in spec:
                        pending.append((directory / spec["path"]).resolve())


def index_key(workspace):
    """Include dirty and untracked sources, manifests and shared local crates."""
    digest = hashlib.sha256(Path(__file__).read_bytes())
    for tool in ("rust-analyzer", "rustc", "cargo"):
        try:
            version = subprocess.run([tool, "--version"], cwd=workspace, capture_output=True)
        except FileNotFoundError:
            raise SystemExit(f"Missing {tool}. Install the pinned Rust tools before running --full.") from None
        if version.returncode:
            raise SystemExit(version.stderr.decode(errors="replace"))
        digest.update(version.stdout)
    for key in ("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_TARGET", "RUSTUP_TOOLCHAIN"):
        digest.update(f"{key}={os.getenv(key, '')}\0".encode())
    inputs = ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml", ".cargo/config.toml"]
    if workspace == ROOT:
        inputs += ["crates", ":!crates/desktop"]
    else:
        inputs.extend(local_crates(workspace))
    paths = subprocess.check_output(
        ["git", "ls-files", "-cot", "--exclude-standard", "-z", "--", *inputs], cwd=ROOT,
    )
    for entry in paths.split(b"\0"):
        if not entry:
            continue
        # Git's tag changes when an untracked declaration becomes part of the report.
        path = ROOT / os.fsdecode(entry[2:])
        if not path.is_file() or path.is_symlink():
            continue
        digest.update(entry + b"\0")
        if path.suffix in {".rs", ".toml", ".lock"}:
            digest.update(hashlib.sha256(path.read_bytes()).digest())
        else:
            # Build scripts and include_str! can depend on resources. Avoid reading large assets.
            stat = path.stat()
            digest.update(f"{stat.st_size}:{stat.st_mtime_ns}".encode())
    return digest.hexdigest()


def workspace_symbols(workspace, tracked):
    start = time.monotonic()
    label = "root" if workspace == ROOT else workspace.relative_to(ROOT)
    # Custom launchers may inject options that cannot be inferred from the active toolchain.
    cacheable = "RUST_ANALYZER" not in os.environ
    key = index_key(workspace) if cacheable else None
    directory = workspace / "target/deadcode"
    directory.mkdir(parents=True, exist_ok=True)
    cache = directory / "symbols.json"
    if cacheable and not FRESH and cache.is_file():
        try:
            data = json.loads(cache.read_bytes())
            if data["key"] == key:
                definitions = {k: tuple(v) for k, v in data["definitions"].items()}
                used = set(data["used"])
                print(f"rust-analyzer {label}: cache hit in {time.monotonic() - start:.2f}s", file=sys.stderr)
                return definitions, used
        except (OSError, ValueError, KeyError, TypeError, AttributeError):
            pass  # A broken cache should cost one scan, never hide findings.

    definitions, used = {}, set()
    command = shlex.split(os.environ.get("RUST_ANALYZER", "rust-analyzer"))
    with tempfile.TemporaryDirectory(dir=directory) as temp:
        index = Path(temp) / "index.scip"
        command.extend(["scip", ".", "--output", str(index)])
        if workspace == ROOT / "crates/desktop":
            # Include references in the feature-gated GPUI tests and capture examples.
            config = Path(temp) / "rust-analyzer.json"
            config.write_text(json.dumps({"cargo": {"features": ["visual-snapshot"]}}))
            command.extend(["--config-path", str(config)])
        result = subprocess.run(
            command,
            cwd=workspace, capture_output=True, text=True,
        )
        if result.returncode or not index.is_file():
            raise SystemExit(f"rust-analyzer scip failed in {label} ({result.returncode})\n{result.stderr[-1800:]}")
        collect_symbols(workspace, index, tracked, definitions, used)
        if cacheable:
            if not definitions:
                raise SystemExit(f"No public definitions indexed in {label}. Check the rust-analyzer toolchain.")
            if index_key(workspace) != key:
                raise SystemExit(f"Inputs changed during analysis of {label}. Rerun to obtain a consistent report.")
            pending = Path(temp) / "symbols.json"
            pending.write_text(json.dumps({"key": key, "definitions": definitions, "used": sorted(used)}))
            pending.replace(cache)
    print(f"rust-analyzer {label}: {time.monotonic() - start:.1f}s", file=sys.stderr)
    return definitions, used


def semantic_unused_exports():
    files = git_files("crates/*.rs")
    tracked = {f for f in files if not f.startswith("crates/workspace-hack/")}
    definitions, used = {}, set()
    for workspace in workspaces():
        items, references = workspace_symbols(workspace, tracked)
        definitions.update(items)
        used.update(references)
    return unused_symbols(files, definitions, used)


# Derive macros can refer to functions through strings that SCIP does not index.
SERDE_ATTRIBUTE = re.compile(r"^\s*#\[\s*serde\s*\(([^\]]*)\)\s*\]", re.M)
SERDE_CALLBACK = re.compile(r'\b(?:deserialize_with|serialize_with|default)\s*=\s*"((?:\w+::)*\w+)"')
CRATE_IMPORT = re.compile(r"^\s*use\s+crate::([\w:]+)(?:\s+as\s+(\w+))?\s*;", re.M)


def serde_callbacks(path, text):
    """Resolve same-file callbacks and explicit crate imports, including module aliases."""
    text = RAW_STRING.sub("", text)
    text = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    imports = {alias or target.split("::")[-1]: target for target, alias in CRATE_IMPORT.findall(text)}
    src = next((parent for parent in Path(path).parents if parent.name == "src"), None)
    for attr in SERDE_ATTRIBUTE.findall(text):
        for ref in SERDE_CALLBACK.findall(attr):
            head, _, tail = ref.partition("::")
            if head in imports:
                ref = imports[head] + ("::" + tail if tail else "")
            elif head == "crate":
                ref = tail
            elif head == "self" or not tail:
                yield path, tail or head
                continue
            else:
                continue
            module, _, name = ref.rpartition("::")
            if src and module:
                base = src.joinpath(*module.split("::"))
                yield str(base.with_suffix(".rs")), name
                yield str(base / "mod.rs"), name


def unused_symbols(files, definitions, used):
    captures = set()
    callbacks = set()
    for path in files:
        text = (ROOT / path).read_text(errors="ignore")
        captures.update(re.findall(r"\{([A-Za-z_][A-Za-z0-9_]*)[}:]", text))
        if "serde" in text:
            callbacks.update(serde_callbacks(path, text))
    unused = {
        item for symbol, item in definitions.items()
        if symbol not in used and item[3] not in captures
        and not (item[2] == "fn" and (item[0], item[3]) in callbacks)
    }
    return ["%s:%d %s %s" % item for item in sorted(unused)]


def collect_symbols(workspace, index, tracked, definitions, used):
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
        if not path:
            continue
        path = (workspace / path).resolve()
        if not path.is_relative_to(ROOT):
            continue
        path = str(path.relative_to(ROOT))
        lines = None
        for symbol, roles, line in occurrences:
            if not symbol or symbol.startswith("local "):
                continue
            if not roles & 1:
                used.add(symbol)
            elif line is not None and path in tracked:
                lines = lines or (ROOT / path).read_text(errors="ignore").splitlines()
                match = PUB_ITEM.match(lines[line]) if line < len(lines) else None
                if match and match.group(1) != "mod" and match.group(2) != "main":
                    definitions[symbol] = (path, line + 1, match.group(1), match.group(2))


def unused_exports():
    if FULL:
        return semantic_unused_exports()
    # Like SCIP, count calls from new modules before git add, but report tracked definitions only.
    tracked = set(git_files("crates/*.rs"))
    texts = {path: (ROOT / path).read_text(errors="ignore")
             for path in git_files("crates/*.rs", include_untracked=True)}
    tokens = collections.Counter(re.findall(r"[A-Za-z_][A-Za-z0-9_]*", "\n".join(texts.values())))
    item = re.compile(
        r"^[ \t]*pub(?:\([^)]*\))?\s+(?:async\s+)?(?:const\s+)?(fn|struct|enum|const|static|type|trait|mod)\s+([A-Za-z_][A-Za-z0-9_]*)",
        re.M,
    )
    found = []
    for path, text in texts.items():
        if path not in tracked or path.startswith("crates/workspace-hack/"):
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
CFG_PATH_ATTR = re.compile(r'^\s*#\[cfg_attr\(.*?,\s*path\s*=\s*"([^"]+)"\s*,?\s*\)\]\s*$')
MOD_RS_NAMES = ("mod.rs", "lib.rs", "main.rs", "build.rs")
CRATE_ROOT_DIRS = ("tests", "benches", "examples", "bin")


def declared_modules(path, *, target_root=False):
    """Files that `mod name;` declarations in `path` load, whatever cfg gates them."""
    source = Path(path)
    text = RAW_STRING.sub("", (ROOT / source).read_text(errors="ignore"))
    text = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    text = re.sub(r"//[^\n]*", "", text)
    owns_dir = target_root or source.name in MOD_RS_NAMES or source.parent.name in CRATE_ROOT_DIRS
    base = source.parent if owns_dir else source.parent / source.stem
    for match in MOD_DECL.finditer(text):
        name = match.group(1)
        explicit = None
        for line in reversed(text[: match.start()].rstrip().splitlines()):
            if not line.strip().startswith("#["):
                break
            # Each platform can select a different file. A conditional path
            # alone still permits the ordinary module on other targets.
            if attr := CFG_PATH_ATTR.match(line):
                yield os.path.normpath(source.parent / attr.group(1))
            elif attr := PATH_ATTR.search(line):
                explicit = attr.group(1)
                break
        if explicit:
            yield os.path.normpath(source.parent / explicit)
        else:
            yield str(base / (name + ".rs"))
            yield str(base / name / "mod.rs")


def cargo_target_roots():
    """Include auto-discovered and feature-gated targets even on a server-only CI host."""
    for workspace in workspaces():
        metadata = subprocess.check_output(
            ["cargo", "metadata", "--no-deps", "--offline", "--locked", "--format-version=1"],
            cwd=workspace,
        )
        for package in json.loads(metadata)["packages"]:
            for target in package["targets"]:
                source = Path(target["src_path"])
                if source.is_relative_to(ROOT):
                    yield source.relative_to(ROOT).as_posix()


def orphan_files():
    compiled = set()
    for workspace in workspaces():
        prefix = workspace.relative_to(ROOT)
        for path in (workspace / "target").rglob("*.d"):
            # Cargo writes relative source paths from the corresponding workspace.
            # Only the first rule lists inputs; later rules repeat them as targets.
            try:
                with path.open(errors="ignore") as dep:
                    rule = dep.readline()
            except (FileNotFoundError, IsADirectoryError):
                continue
            if ".rs" not in rule:
                continue
            for token in re.split(r"(?<!\\)\s+", rule):
                if not token.endswith(".rs"):
                    continue
                token = token.replace("\\ ", " ")
                if os.path.isabs(token):
                    if not token.startswith(str(ROOT) + os.sep):
                        continue
                    token = os.path.relpath(token, ROOT)
                else:
                    token = os.path.join(prefix, token)
                compiled.add(os.path.normpath(token))
    if not compiled:
        return None
    tracked = set(git_files("crates/*.rs"))
    # A module behind a cfg this build did not enable (another OS, a feature) is still part of a
    # module tree the build compiled: follow `mod` declarations out from the compiled files.
    roots = set(cargo_target_roots())
    reached, pending = set(), list(tracked & (compiled | roots))
    while pending:
        path = pending.pop()
        if path in reached:
            continue
        reached.add(path)
        modules = declared_modules(path, target_root=path in roots)
        pending.extend(p for p in modules if p in tracked and p not in reached)
    return sorted(tracked - reached)


def imported_scripts(path, data):
    """Top-level scripts may be imported by module name without the .py suffix."""
    for node in ast.walk(ast.parse(data, filename=path)):
        if isinstance(node, ast.Import):
            for alias in node.names:
                yield alias.name.removeprefix("scripts.")
        elif isinstance(node, ast.ImportFrom) and not node.level:
            if node.module == "scripts":
                yield from (alias.name for alias in node.names)
            elif node.module:
                yield node.module.removeprefix("scripts.")


def unused_scripts():
    files = git_files("scripts")
    entries = {"/".join(Path(p).parts[:2]) for p in files}
    if not entries:
        return []
    needles = {p: (Path(p).name if Path(p).suffix else p).encode() for p in entries}
    # A single repository search finds candidates for every script. Check each name
    # separately because two different scripts can have overlapping filenames.
    hits = subprocess.run(
        ["git", "grep", "-lzF", "-f", "-", "--", ".", ":!Cargo.lock", ":!.config/deadcode.toml"],
        cwd=ROOT, input=b"\n".join(sorted(needles.values())), capture_output=True,
    )
    if hits.returncode not in (0, 1):
        hits.check_returncode()
    unused = set(entries)
    for raw_path in hits.stdout.split(b"\0"):
        if not raw_path:
            continue
        path = os.fsdecode(raw_path)
        data = (ROOT / path).read_bytes()
        for entry, needle in needles.items():
            if path != entry and not path.startswith(entry + "/") and needle in data:
                unused.discard(entry)

    # Only unresolved Python files need a second check for imports by module name.
    modules = {Path(p).stem: p for p in unused if p.endswith(".py")}
    if modules:
        for path in files:
            if path.endswith(".py"):
                for name in imported_scripts(path, (ROOT / path).read_bytes()):
                    if name in modules and modules[name] != path:
                        unused.discard(modules[name])
    return sorted(unused)


CHECKS = {
    "unused-deps": unused_deps,
    "unused-workspace-deps": unused_workspace_deps,
    "unused-exports": unused_exports,
    "orphan-files": orphan_files,
    "unused-scripts": unused_scripts,
}

SKIPPED = {
    "unused-deps": "cargo-machete not installed: cargo install --locked cargo-machete",
    "orphan-files": "no dep-info in target/: build first or pass --build",
}


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--build", action="store_true", help="run cargo check --workspace --all-targets first")
    parser.add_argument("--full", action="store_true", help="add the Rust semantic reference check")
    parser.add_argument("--fresh", action="store_true", help="rebuild both semantic indexes with --full")
    args = parser.parse_args()
    global FULL, FRESH
    FULL, FRESH = args.full, args.fresh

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
            key = "%s:%s" % (name, re.sub(r":\d+ ", " ", finding) if name == "unused-exports" else finding)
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
