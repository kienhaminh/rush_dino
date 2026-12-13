"""Select relocatable Cargo 1.100 debug units for a fresh RushDino checkout."""

import hashlib
import os
from pathlib import Path
import shutil
import time


def snapshot(root, paths):
    """Include names, contents and directory changes (including deleted inputs)."""
    digest = hashlib.sha256()
    newest = 0

    def visit(path):
        nonlocal newest
        if path.is_symlink():
            raise ValueError("symlinked input")
        stat = path.stat()
        newest = max(newest, stat.st_ctime_ns, stat.st_mtime_ns)
        digest.update(os.fsencode(path.relative_to(root)) + b"\0")
        if path.is_dir():
            for child in sorted(path.iterdir()):
                if child.name != ".DS_Store":
                    visit(child)
        elif path.is_file():
            digest.update(hashlib.sha256(path.read_bytes()).digest())
        else:
            raise ValueError("unsupported input")

    for rel in paths:
        visit(root / rel)
    return digest.digest(), newest


def same_inputs(source, paths):
    try:
        original, newest = snapshot(source, paths)
        if original == snapshot(Path.cwd(), paths)[0]:
            return newest
    except (OSError, ValueError):
        pass
    return None


def unit_stamp(unit, crate, workspace):
    """Return the freshness marker only for known, checkout-independent inputs."""
    if (unit / "run").is_dir():
        # Only these no-codegen build scripts have been checked for relocation.
        if crate.name in ("common", "workspace-hack"):
            return unit / "run/stdout"
        return None
    stamps = list((unit / "fingerprint").glob("dep-*"))
    depfiles = list((unit / "out").glob("*.d"))
    if len(stamps) != 1 or len(depfiles) != 1:
        return None
    # rustc records paths from include! and environment reads (including paths
    # embedded in integration tests) here. Leave unfamiliar formats to Cargo.
    lines = depfiles[0].read_text().splitlines()
    if not lines or ": " not in lines[0]:
        return None
    if any(
        line.startswith("# env-dep:") and not line.startswith("# env-dep:CARGO_PKG_")
        for line in lines
    ):
        return None
    inputs = lines[0].split(": ", 1)[1].split()
    if not inputs or any(
        not (workspace / item).resolve(strict=True).is_relative_to(crate)
        for item in inputs
    ):
        return None
    return stamps[0]


def script_timestamp(crate, stamp):
    """The two build scripts can be older than unrelated changes in src/."""
    paths = [Path("build.rs"), Path("Cargo.toml")]
    if stamp.name == "stdout":
        lines = stamp.read_text().splitlines()
        if not lines:
            raise ValueError("missing rerun inputs")
        for line in lines:
            key, _, value = line.partition("=")
            path = Path(value)
            if (
                key != "cargo:rerun-if-changed"
                or not value
                or path.is_absolute()
                or ".." in path.parts
            ):
                raise ValueError("unrecognized build script")
            paths.append(path)
    return snapshot(crate, paths)[1]


def local_units(source):
    """Yield validated units. Cargo still checks features, profiles and dependencies."""
    shared = [Path("Cargo.toml")]
    for path in (
        Path("Cargo.lock"),
        Path("rust-toolchain.toml"),
        Path(".cargo/config.toml"),
    ):
        if path.exists() or (source / path).exists():
            shared.append(path)
    if same_inputs(source, shared) is None:
        return
    build = source / "target/debug/build"
    for package in build.glob("rushdino-*"):
        if package.is_symlink() or not package.is_dir():
            continue
        name = package.name.removeprefix("rushdino-")
        if name in ("desktop", ".", "..", ""):
            continue
        rel = Path("crates") / name
        if not (rel / "Cargo.toml").is_file():
            continue
        latest = same_inputs(source, [rel])
        if latest is None:
            continue
        for unit in package.iterdir():
            if unit.is_symlink() or not unit.is_dir():
                continue
            try:
                stamp = unit_stamp(unit, source / rel, source)
                if not stamp:
                    continue
                newest = latest
                if stamp.name == "stdout" or stamp.name.startswith("dep-build-script-"):
                    newest = script_timestamp(source / rel, stamp)
                if stamp.stat().st_mtime_ns > newest:
                    yield unit, stamp.relative_to(unit)
            except (OSError, ValueError):
                continue


def clone_local(source, build, clone):
    """Rebase only verified copies, preserving Cargo's dependency time ordering."""

    checked = time.time_ns()
    times = {}
    reused = set()
    for unit, marker in local_units(source):
        dest = build / unit.parent.name / unit.name
        shutil.copytree(unit, dest, symlinks=True, copy_function=clone)
        reused.add(unit.parent.name)
        # Cargo compares inputs against dep-info and outputs against dependency
        # outputs (including build-script stdout). Preserve the original order
        # so an older consumer of a rebuilt dependency stays dirty.
        for path in [dest / marker, *(dest / "out").glob("*")]:
            if not path.is_symlink() and path.is_file():
                times[path] = path.stat().st_mtime_ns
    # Use the time before scanning, never a future timestamp. A concurrent
    # edit must still invalidate the copied unit.
    order = {
        t: checked - i for i, t in enumerate(sorted(set(times.values()), reverse=True))
    }
    for path, original in times.items():
        stamp = order[original]
        os.utime(path, ns=(stamp, stamp), follow_symlinks=False)
    return len(reused)
