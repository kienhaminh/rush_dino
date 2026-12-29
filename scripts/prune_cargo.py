"""Conservative cleanup for Cargo's modern debug and release layouts.

Remove superseded workspace builds and invalidated remnants. Cargo owns the
format, so unfamiliar layouts, output files and ambiguous ownership stay put.
"""
from collections import defaultdict
from contextlib import ExitStack
import fcntl
import heapq
import json
import math
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time

DAY = 86400
GIB = 1024**3
RETRY = 75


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
    if not re.fullmatch(r"[A-Za-z0-9_-]+", stem):
        return None
    if not stem.endswith("-" + unit.name) and stamp.name != "bin-" + stem:
        return None
    if (out / ("lib" + stem + ".rlib")).is_file():
        kind = "library"
    elif (out / stem).is_file() and (out / stem).stat().st_mode & 0o111:
        kind = "executable"
    elif (out / ("lib" + stem + ".rmeta")).is_file():
        kind = "metadata"
    elif any(out.glob(stem + ".*.rcgu.o")):
        kind = "fragment"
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
        if path.suffix in {"", ".rlib", ".rmeta"}:
            published = profile / path.name.replace("-" + unit.name, "")
            if published.exists() and published.stat().st_size == path.stat().st_size:
                return False
    for path in unit.glob("*/*"):
        if not path.is_file() or path.stat().st_nlink != 1 or path.stat().st_mtime > cutoff:
            return False
    return True


def candidates(root, profile, cutoff, sources):
    by_id = defaultdict(set)
    edges = defaultdict(set)
    groups = defaultdict(list)
    eligible = set()
    orphans = set()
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
                if raw and not re.fullmatch("[a-f0-9]{16}", raw):
                    continue
                if raw:
                    # Cargo stores dependency fingerprints as little-endian hex.
                    by_id[int.from_bytes(bytes.fromhex(raw), "little")].add(unit)
                key = variant(unit, stamp, data, inputs, root)
                if key is None:
                    continue
                # Cargo clears a stamp before rebuilding. Neither an empty stamp
                # nor leftover objects alone can displace a completed build.
                if not raw or key[2] == "fragment":
                    orphans.add(unit)
                else:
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
    return {unit: (unit in orphans, {child for dep in edges[unit]
                                    for child in by_id[dep] if child in eligible})
            for unit in eligible}


def plan(units, budget):
    """Every prefix must leave the dependencies of every survivor intact."""
    parents = defaultdict(set)
    ready = []
    for unit, (_, children) in units.items():
        for child in children:
            parents[child].add(unit)

    def enqueue(unit):
        files = [p.stat() for p in unit.glob("*/*")]
        heapq.heappush(ready, (max(f.st_mtime_ns for f in files), unit,
                               sum(f.st_blocks * 512 for f in files)))

    for unit in units:
        if not parents[unit]:
            enqueue(unit)
    selected = []
    total = 0
    while ready and total < budget:
        _, unit, size = heapq.heappop(ready)
        selected.append(unit)
        total += size
        for child in units[unit][1]:
            parents[child].remove(unit)
            if not parents[child]:
                enqueue(child)
    return selected, total


def disk_usage(target):
    return int(subprocess.check_output(["du", "-sk", str(target)]).split()[0]) * 1024


def open_paths():
    # Build locks do not cover the lifetime of test runners. Scope the second
    # guard to actual open paths, not process names on the entire machine.
    opened = subprocess.check_output(["lsof", "-nP", "-Fn"], timeout=15)
    names = {os.fsdecode(line[1:]) for line in opened.splitlines() if line.startswith(b"n/")}
    if not names:
        raise ValueError("cannot verify open files")
    return names


def profiles(target):
    if target.resolve() != target:
        raise ValueError(f"redirected target: {target}")
    for name in ("debug", "release"):
        profile = target / name
        if profile.is_symlink() or (profile / "build").is_symlink():
            raise ValueError(f"redirected profile: {profile}")
        if profile.is_dir():
            yield profile


def lock(stack, path):
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    stack.callback(os.close, fd)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError as exc:
        raise BlockingIOError(f"locked {path}") from exc


def lock_profiles(stack, target, manual=False):
    result = []
    for profile in profiles(target):
        if manual or (profile / "build").is_dir():
            for name in (".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"):
                if not manual or (profile / name).exists():
                    lock(stack, profile / name)
            result.append(profile)
    return result


def manual_check():
    target = Path.cwd() / "target"
    with ExitStack() as stack:
        lock_profiles(stack, target, manual=True)
        for profile in profiles(target):
            for child in ("deps", ".fingerprint", "incremental", "examples"):
                if (profile / child).is_symlink():
                    raise ValueError(f"redirected {child} in {profile}")
        locks = {".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock", ".rushdino-artifact-lock"}
        if any(name.startswith(str(target) + "/") and Path(name).name not in locks
               for name in open_paths()):
            raise BlockingIOError(f"open files in {target}")


def checkouts():
    """Only include live Git worktrees of this repository, never arbitrary siblings."""
    raw = subprocess.check_output(["git", "worktree", "list", "--porcelain", "-z"])
    roots = [Path(os.fsdecode(f[9:])) for f in raw.split(b"\0") if f.startswith(b"worktree ")]
    if not roots or Path.cwd() not in roots:
        sys.exit("prune-target: cannot identify current worktree")
    main = roots[0]
    linked = []
    for root in roots[1:]:
        if not root.is_absolute() or root.resolve() != root or (root / ".git").is_symlink():
            continue
        # Stale registrations can point to a newly created, unrelated checkout.
        try:
            admin = (root / ".git").read_text().strip()
            if not admin.startswith("gitdir: "):
                continue
            directory = (root / admin[8:]).resolve()
            if directory.parent != (main / ".git/worktrees").resolve():
                continue
            if (directory / "gitdir").read_text().strip() == str(root / ".git"):
                linked.append(root)
        except OSError:
            continue
    return main, linked


def budgets():
    main, linked = checkouts()
    scope = os.environ.get("RUSHDINO_PRUNE_WORKSPACE", "")
    if Path.cwd() == main:
        if scope != "desktop":
            yield "ROOT", 14, [(main, Path("."))], main / "target/.rushdino-prune-time"
        if scope != "root":
            yield "DESKTOP", 12, [(main, Path("crates/desktop"))], main / "crates/desktop/target/.rushdino-prune-time"
    if linked:
        roots = [(w, sub) for w in linked for sub in (Path("."), Path("crates/desktop"))]
        yield "WORKTREES", 10, roots, Path.cwd() / "target/.rushdino-worktrees-time"


def collect(held, roots, cutoff, pooled):
    """Keep the locks through planning and deletion. Never wait for another checkout."""
    units = {}
    deferred = False
    source_maps = {}
    leases = set()
    for checkout, sub in roots:
        root = checkout / sub
        target = root / "target"
        local = Path.cwd() / sub
        try:
            if pooled and checkout != Path.cwd() and checkout not in leases:
                lease = checkout / "target/.rushdino-artifact-lock"
                if lease.exists():
                    if lease.resolve() != lease:
                        raise ValueError("redirected lease")
                    lock(held, lease)
                leases.add(checkout)
            if sub not in source_maps:
                # Do not execute tools or Cargo configuration from sibling branches.
                source_maps[sub] = workspace_sources(local)
            sources = {name: {root / p.relative_to(local) for p in paths if p.is_relative_to(local)}
                       for name, paths in source_maps[sub].items()}
            with ExitStack() as stack:
                locked = lock_profiles(stack, target)
                found = {}
                for profile in locked:
                    found.update(candidates(root, profile, cutoff, sources))
                if found:
                    units.update(found)
                    held.enter_context(stack.pop_all())
        except BlockingIOError as exc:
            print(f"prune-target: busy {root} ({exc})", file=sys.stderr)
            deferred = True
        except (OSError, ValueError, TypeError, KeyError, IndexError) as exc:
            # A missing lock, foreign layout or concurrently removed checkout
            # cannot make another worktree unsafe to inspect.
            print(f"prune-target: skipping {root} ({exc})", file=sys.stderr)
    return units, deferred


def prune(key, default, roots, marker, days, mode):
    high = float(os.environ.get(f"PRUNE_{key}_GIB", default))
    if high == 0:
        return
    low = float(os.environ.get(f"PRUNE_{key}_LOW_GIB", high * 0.8))
    if not 0 < low < high or not math.isfinite(high):
        raise ValueError(f"expected 0 < PRUNE_{key}_LOW_GIB < PRUNE_{key}_GIB")
    if marker.parent.resolve() != marker.parent:
        raise ValueError("redirected cleanup marker")
    if mode == "auto" and marker.exists() and time.time() - marker.stat().st_mtime < 3600:
        return
    roots = [(w, sub) for w, sub in roots if (w / sub / "target").is_dir()
             and (w / sub / "target").resolve() == w / sub / "target"]
    if not roots:
        return
    pooled = key == "WORKTREES"
    with ExitStack() as held:
        if pooled:
            lock(held, Path(subprocess.check_output(
                ["git", "rev-parse", "--path-format=absolute", "--git-common-dir"], text=True
            ).strip()))
        size = sum(disk_usage(w / sub / "target") for w, sub in roots)
        over = size > high * GIB
        print(f"prune-target: {key.lower()} ({len(roots)} targets) {size/GIB:.2f} GiB, "
              f"high {high:g}, low {low:g} GiB, age {days:g} days")
        if over or mode == "--dry-run":
            units, deferred = collect(held, roots, time.time() - days * DAY, pooled)
            paths, total = plan(units, size - low * GIB if over else 0)
            if paths and mode != "--dry-run":
                opened = open_paths()
                # Drop the entire affected target, including its dependencies.
                # Replan so an idle peer can still release space.
                active = {unit.parents[3] for unit in units
                          if any(str(p) in opened for p in [unit, *unit.rglob("*")])}
                if active:
                    deferred = True
                    print(f"prune-target: open artifacts in {sorted(map(str, active))}", file=sys.stderr)
                    units = {p: v for p, v in units.items() if p.parents[3] not in active}
                    paths, total = plan(units, size - low * GIB)
            orphans = sum(units[p][0] for p in paths)
            if mode == "--dry-run":
                selected = set(paths)
                for path in sorted(units):
                    status = "remove" if path in selected else "keep"
                    reason = "orphan" if units[path][0] else "superseded"
                    print(f"  eligible: {path} ({reason}, {status})")
                print(f"{len(units)} eligible units, would remove {len(paths)} "
                      f"({orphans} orphan), {total} allocated bytes before activity checks")
                return
            for path in paths:
                shutil.rmtree(path)
            print(f"prune-target: removed {len(paths)} units ({orphans} orphan), "
                  f"{total} allocated bytes from {key.lower()}")
            if deferred:
                raise BlockingIOError("retry after active build")
    if mode == "auto":
        fd = os.open(marker, os.O_CREAT | os.O_WRONLY | os.O_NOFOLLOW | os.O_NONBLOCK, 0o600)
        try:
            if os.fstat(fd).st_nlink == 1:
                os.utime(fd)
        finally:
            os.close(fd)


def schedule():
    """Coalesce busy notifications without holding the managed build lease."""
    delay = float(os.environ.get("PRUNE_RETRY_SECONDS", "30"))
    if delay == 0:
        return
    if not 0 < delay <= 3600:
        sys.exit("prune-target: expected PRUNE_RETRY_SECONDS between 0 and 3600")
    target = Path("target")
    if target.is_symlink():
        sys.exit("prune-target: refusing symlinked target")
    log = target / ".rushdino-prune-retry.log"
    fd = os.open(log, os.O_CREAT | os.O_APPEND | os.O_WRONLY | os.O_NOFOLLOW | os.O_NONBLOCK, 0o600)
    with os.fdopen(fd, "a") as stream:
        if not log.is_file() or os.fstat(fd).st_nlink != 1:
            sys.exit("prune-target: unsafe retry log")
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return
        if os.fstat(fd).st_size > 1024 * 1024:
            os.ftruncate(fd, 0)
        subprocess.Popen([sys.executable, __file__, "retry", str(delay)],
                         stdin=subprocess.DEVNULL, stdout=stream, stderr=stream,
                         start_new_session=True)
    print(f"prune-target: retry in {delay:g}s, see {log}", file=sys.stderr)


def retry_when_idle(delay):
    # Re-enter through the shell to acquire a fresh lease and repeat all guards.
    script = Path(__file__).with_name("prune-target.sh")
    env = {**os.environ, "RUSHDINO_PRUNE_RETRY": "1"}
    env.pop("RUSHDINO_ARTIFACT_LEASE", None)
    for attempt in range(1, 11):
        time.sleep(delay)
        log = Path("target/.rushdino-prune-retry.log")
        if not log.exists() or not os.path.samestat(log.stat(), os.fstat(1)):
            return
        print(f"{time.ctime()} retry {attempt}/10", flush=True)
        if subprocess.call(["bash", str(script), "auto"], env=env) != RETRY:
            return
    print("prune-target: still busy, will check on next auto invocation")


if __name__ == "__main__":
    if sys.argv[1:] == ["manual-check"]:
        try:
            manual_check()
        except (OSError, subprocess.SubprocessError, ValueError) as exc:
            sys.exit(f"prune-target: skipping manual clean ({exc})")
        sys.exit(0)
    if sys.argv[1:] == ["schedule"]:
        sys.exit(schedule())
    if len(sys.argv) == 3 and sys.argv[1] == "retry":
        sys.exit(retry_when_idle(float(sys.argv[2])))
    if len(sys.argv) != 3 or sys.argv[2] not in {"", "auto", "--dry-run"} or not float(sys.argv[1]) > 0:
        sys.exit("use scripts/prune-target.sh stale [--dry-run]")
    retry = False
    for key, default, roots, marker in budgets():
        try:
            prune(key, default, roots, marker, float(sys.argv[1]), sys.argv[2])
        except BlockingIOError as exc:
            print(f"prune-target: busy {key} ({exc})", file=sys.stderr)
            retry = True
        except (OSError, subprocess.SubprocessError, ValueError, KeyError, TypeError, IndexError) as exc:
            print(f"prune-target: skipping {key} ({exc})", file=sys.stderr)
    if retry and sys.argv[2] == "auto":
        sys.exit(RETRY)
