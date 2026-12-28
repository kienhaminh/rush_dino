"""Conservative cleanup for Cargo's debug/build/<package>/<unit> layout.

Only a completed, superseded workspace unit can be removed. Cargo owns the
format, so unfamiliar layouts, output files and ambiguous ownership stay put.
"""
from collections import defaultdict
from contextlib import ExitStack
import fcntl
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time

DAY = 86400


def workspace_sources(root):
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--frozen", "--no-deps", "--format-version", "1"],
        cwd=root, env={**os.environ, "RUSTC_WRAPPER": ""},
    ))
    return {
        package["name"]: {Path(t["src_path"]).resolve() for t in package["targets"]}
        for package in metadata["packages"] if package["id"] in metadata["workspace_members"]
    }


def variant(unit, stamp, data, sources, root):
    """Separate check-only artifacts from runnable, test and library builds."""
    out = unit / "out"
    if not stamp.name.startswith(("lib-", "bin-", "test-", "example-")):
        return None
    info = list(out.glob("*.d"))
    if len(info) != 1:
        return None
    _, _, inputs = info[0].read_text().split("\n", 1)[0].partition(": ")
    if not any((root / token).resolve() in sources for token in inputs.split() if token.endswith(".rs")):
        return None
    stem = info[0].stem
    if not stem.endswith("-" + unit.name) and stamp.name != "bin-" + stem:
        return None
    if (out / ("lib" + stem + ".rlib")).is_file():
        kind = "library"
    elif (out / stem).is_file() and (out / stem).stat().st_mode & 0o111:
        kind = "executable"
    elif any(out.glob("*.rmeta")):
        kind = "metadata"
    else:
        return None
    return (unit.parent, stamp.name, kind, data["profile"], data["features"],
            tuple(data["rustflags"]), data["compile_kind"])


def disposable(unit, stamp, cutoff):
    """Reject links, recent writes, unknown files and copies of published outputs."""
    if {p.name for p in unit.iterdir()} != {"out", "fingerprint"}:
        return False
    profile = unit.parents[2]
    allowed = {stamp.name, stamp.name + ".json", "dep-" + stamp.name,
               "output-" + stamp.name, "invoked.timestamp"}
    for path in (unit / "fingerprint").iterdir():
        if path.name not in allowed:
            return False
    out = unit / "out"
    stem = next(out.glob("*.d")).stem
    outputs = {stem + ".d", "lib" + stem + ".rlib", "lib" + stem + ".rmeta"}
    for path in out.iterdir():
        object_file = path.name.startswith(stem + ".") and path.name.endswith(".rcgu.o")
        executable = path.name == stem and path.stat().st_mode & 0o111
        if path.name not in outputs and not object_file and not executable:
            return False
        if path.suffix in {"", ".rlib"}:
            published = profile / path.name.replace("-" + unit.name, "")
            if published.exists() and published.stat().st_size == path.stat().st_size:
                return False
    for path in unit.glob("*/*"):
        if not path.is_file() or path.stat().st_nlink != 1 or path.stat().st_mtime > cutoff:
            return False
    return True


def candidates(root, profile, cutoff):
    sources = workspace_sources(root)
    by_id = defaultdict(set)
    edges = defaultdict(set)
    groups = defaultdict(list)
    eligible = set()
    for package, inputs in sources.items():
        directory = profile / "build" / package
        if not directory.is_dir():
            continue
        if directory.is_symlink():
            raise ValueError("symlinked package")
        for unit in directory.iterdir():
            if not re.fullmatch("[0-9a-f]{16}", unit.name):
                continue
            if unit.is_symlink() or any(p.is_symlink() for p in unit.rglob("*")):
                raise ValueError("symlink in " + str(unit))
            records = list((unit / "fingerprint").glob("*.json"))
            for record in records:
                data = json.loads(record.read_text())
                edges[unit].update(dep[3] for dep in data["deps"])
                stamp = record.with_suffix("")
                if not stamp.is_file() or len(records) != 1:
                    continue
                raw = stamp.read_text()
                if not re.fullmatch("[a-f0-9]{16}", raw):
                    continue
                # Cargo stores the u64 dependency fingerprint as little-endian hex.
                by_id[int.from_bytes(bytes.fromhex(raw), "little")].add(unit)
                key = variant(unit, stamp, data, inputs, root)
                if key is not None:
                    groups[key].append((stamp.stat().st_mtime_ns, unit))
                    if disposable(unit, stamp, cutoff):
                        eligible.add(unit)

    # Keep ties, and recursively protect dependencies of *every* retained unit,
    # including recent builds, build scripts and other feature combinations.
    for group in groups.values():
        newest = max(t for t, _ in group)
        eligible.difference_update(u for t, u in group if t == newest)
    pending = list(edges.keys() - eligible)
    while pending:
        for dep in edges[pending.pop()]:
            for child in by_id[dep] & eligible:
                eligible.remove(child)
                pending.append(child)
    return sorted(eligible)


def busy(paths):
    # Cargo can release its build locks while a test runner is still active.
    commands = subprocess.check_output(["ps", "-A", "-o", "comm="], text=True, timeout=5)
    if not commands.strip():
        raise ValueError("cannot verify running processes")
    if any(Path(cmd.strip()).name in {"cargo", "cargo-nextest", "rustc", "rustdoc"}
           for cmd in commands.splitlines()):
        return True
    opened = subprocess.check_output(["lsof", "-nP", "-Fn"], timeout=10)
    names = {os.fsdecode(line[1:]) for line in opened.splitlines() if line.startswith(b"n/")}
    if not names:
        raise ValueError("cannot verify open files")
    return any(str(p.resolve()) in names for unit in paths for p in [unit, *unit.rglob("*")])


def prune(root, limit, days, mode):
    target = root / "target"
    profile = target / "debug"
    build = profile / "build"
    if not build.is_dir():
        return
    if build.resolve() != Path.cwd() / build:
        raise ValueError("refusing symlinked build directories")
    marker = target / ".rushdino-prune-time"
    if mode == "auto" and marker.exists() and time.time() - marker.stat().st_mtime < DAY:
        return
    size = int(subprocess.check_output(["du", "-sk", str(target)]).split()[0]) * 1024
    over = size > limit * 1024**3
    if mode != "auto":
        print(f"{target}: {size / 1024**3:.2f} GiB (threshold {limit:g} GiB)")
    if over or mode == "--dry-run":
        with ExitStack() as stack:
            for name in (".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"):
                lock = profile / name
                if not lock.exists():
                    raise ValueError(f"missing lock {lock}")
                fd = os.open(lock, os.O_RDWR | os.O_NOFOLLOW)
                stack.callback(os.close, fd)
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            paths = candidates(root, profile, time.time() - days * DAY)
            if paths and busy(paths):
                print(f"prune-target: active build/test or open files, keeping {target}", file=sys.stderr)
                return
            total = sum(f.stat().st_size for p in paths for f in p.glob("*/*"))
            if mode == "--dry-run":
                for path in paths:
                    print(f"  eligible: {path}")
                print(f"{len(paths)} eligible units, {total} bytes, would remove {len(paths) if over else 0}")
            else:
                for path in paths:
                    shutil.rmtree(path)
                print(f"prune-target: removed {len(paths)} stale units, {total} bytes from {profile}")
    if mode == "auto":
        fd = os.open(marker, os.O_CREAT | os.O_WRONLY | os.O_NOFOLLOW, 0o600)
        try:
            if os.fstat(fd).st_nlink == 1:
                os.utime(fd)
        finally:
            os.close(fd)


if __name__ == "__main__":
    if len(sys.argv) != 3 or sys.argv[2] not in {"", "auto", "--dry-run"} or not float(sys.argv[1]) > 0:
        sys.exit("use scripts/prune-target.sh stale [--dry-run]")
    for root, key, default in [(Path("."), "PRUNE_ROOT_GIB", 10),
                               (Path("crates/desktop"), "PRUNE_DESKTOP_GIB", 15)]:
        try:
            limit = float(os.environ.get(key, default))
            if limit > 0:
                prune(root, limit, float(sys.argv[1]), sys.argv[2])
        except (OSError, subprocess.SubprocessError, ValueError, KeyError, TypeError, IndexError) as exc:
            print(f"prune-target: skipping {root} ({exc})", file=sys.stderr)
