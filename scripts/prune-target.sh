#!/usr/bin/env bash
# Lightweight Cargo target cleaner: removes workspace crate artifacts while keeping
# third-party dependency builds warm, and auto-prunes stale duplicate build hashes.
#
#   scripts/prune-target.sh            remove workspace crate artifacts (keeps third-party deps)
#   scripts/prune-target.sh auto [--quiet] [--target root|desktop|both]
#                                      prune stale duplicate build hashes & old incremental caches
#   scripts/prune-target.sh stale [N]  prune duplicate hashes & incremental caches untouched for N days (default 3)
#   scripts/prune-target.sh --all      full `cargo clean` in root and crates/desktop
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd -P)"
cd "$ROOT"

auto_prune() {
  [[ "${RUSHDINO_NO_AUTO_PRUNE:-0}" == "1" ]] && return 0
  local quiet=0 scope="both"
  while (($#)); do
    case "$1" in
      --quiet) quiet=1; shift ;;
      --target)
        scope="${2:?--target needs root, desktop, or both}"
        shift 2
        ;;
      *)
        echo "usage: $0 auto [--quiet] [--target root|desktop|both]" >&2
        exit 2
        ;;
    esac
  done
  case "$scope" in
    root|desktop|both) ;;
    *)
      echo "prune-target: invalid --target '$scope' (expected root, desktop, or both)" >&2
      exit 2
      ;;
  esac

  local prune_root="${RUSHDINO_PRUNE_ROOT:-$ROOT}"
  python3 - "$prune_root" "$scope" "$quiet" <<'PY'
import fcntl
import os
import shutil
import sys
import time

root, scope, quiet_arg = sys.argv[1], sys.argv[2], sys.argv[3]
quiet = quiet_arg == "1"

keep_hashes = int(os.environ.get("RUSHDINO_PRUNE_KEEP_HASHES", "2"))
recent_secs = float(os.environ.get("RUSHDINO_PRUNE_RECENT_SECS", "7200"))
incremental_secs = float(os.environ.get("RUSHDINO_PRUNE_INCREMENTAL_SECS", "86400"))
min_interval = float(os.environ.get("RUSHDINO_PRUNE_MIN_INTERVAL", "600"))
quiet_threshold_bytes = 50 * 1024 * 1024

targets = []
if scope in ("root", "both"):
    targets.append(os.path.join(root, "target"))
if scope in ("desktop", "both"):
    targets.append(os.path.join(root, "crates", "desktop", "target"))

def fast_mtime(path: str) -> float:
    mt = os.stat(path).st_mtime
    out_dir = os.path.join(path, "out")
    if os.path.isdir(out_dir):
        try:
            mt = max(mt, os.stat(out_dir).st_mtime)
            with os.scandir(out_dir) as it:
                for entry in it:
                    try:
                        em = entry.stat(follow_symlinks=False).st_mtime
                        if em > mt:
                            mt = em
                    except OSError:
                        pass
        except OSError:
            pass
    else:
        try:
            with os.scandir(path) as it:
                for entry in it:
                    try:
                        em = entry.stat(follow_symlinks=False).st_mtime
                        if em > mt:
                            mt = em
                    except OSError:
                        pass
        except OSError:
            pass
    return mt

def dir_size(path: str) -> int:
    tot = 0
    for r, _, fs in os.walk(path):
        for fn in fs:
            try:
                tot += os.lstat(os.path.join(r, fn)).st_size
            except OSError:
                pass
    return tot

def touch(path: str, ts: float) -> None:
    try:
        with open(path, "a"):
            os.utime(path, (ts, ts))
    except OSError:
        pass

now = time.time()
for target_dir in targets:
    if not os.path.isdir(target_dir):
        continue

    stamp_path = os.path.join(target_dir, ".prune-target.stamp")
    if min_interval > 0 and os.path.exists(stamp_path):
        try:
            if (now - os.path.getmtime(stamp_path)) < min_interval:
                continue
        except OSError:
            pass

    lock_path = os.path.join(target_dir, ".prune-target.lock")
    try:
        lock_fh = open(lock_path, "a+")
    except OSError:
        continue

    try:
        try:
            fcntl.flock(lock_fh.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            continue

        # Skip if Cargo is actively holding .cargo-lock in this target directory.
        cargo_lock_path = os.path.join(target_dir, ".cargo-lock")
        if os.path.exists(cargo_lock_path):
            try:
                with open(cargo_lock_path, "r+") as clf:
                    try:
                        fcntl.flock(clf.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
                    except BlockingIOError:
                        continue
                    fcntl.flock(clf.fileno(), fcntl.LOCK_UN)
            except OSError:
                pass

        removed_hashes = 0
        removed_inc = 0
        freed_bytes = 0

        build_dir = os.path.join(target_dir, "debug", "build")
        if os.path.isdir(build_dir):
            recent_cutoff = now - recent_secs
            try:
                crates = list(os.scandir(build_dir))
            except OSError:
                crates = []
            for crate in crates:
                if not crate.is_dir(follow_symlinks=False):
                    continue
                hashes = []
                try:
                    with os.scandir(crate.path) as it:
                        for h in it:
                            if not h.is_dir(follow_symlinks=False):
                                continue
                            try:
                                hashes.append((fast_mtime(h.path), h.path))
                            except OSError:
                                pass
                except OSError:
                    continue
                if len(hashes) <= max(keep_hashes, 1):
                    continue
                hashes.sort(reverse=True)
                for idx, (mt, hp) in enumerate(hashes):
                    if idx < keep_hashes or mt >= recent_cutoff:
                        continue
                    freed_bytes += dir_size(hp)
                    shutil.rmtree(hp, ignore_errors=True)
                    removed_hashes += 1

        inc_dir = os.path.join(target_dir, "debug", "incremental")
        if os.path.isdir(inc_dir):
            inc_cutoff = now - incremental_secs
            try:
                entries = list(os.scandir(inc_dir))
            except OSError:
                entries = []
            for entry in entries:
                if not entry.is_dir(follow_symlinks=False):
                    continue
                try:
                    mt = fast_mtime(entry.path)
                except OSError:
                    continue
                if mt < inc_cutoff:
                    freed_bytes += dir_size(entry.path)
                    shutil.rmtree(entry.path, ignore_errors=True)
                    removed_inc += 1

        touch(stamp_path, now)

        if (removed_hashes or removed_inc) and (not quiet or freed_bytes >= quiet_threshold_bytes):
            gb = freed_bytes / (1024 ** 3)
            print(
                f"prune-target: pruned {removed_hashes} old hashes, "
                f"{removed_inc} incremental dirs ({gb:.2f} GB) in {target_dir}"
            )
    finally:
        lock_fh.close()
PY
}

clean_workspace_crates() {
  local dir="$1"
  [[ -d "$dir/target" ]] || return 0
  local before after pkgs
  before="$(du -sh "$dir/target" | cut -f1)"
  pkgs="$(cd "$dir" && cargo metadata --no-deps --format-version 1 \
    | python3 -c 'import json,sys; print(" ".join(p["name"] for p in json.load(sys.stdin)["packages"]))')"
  for pkg in $pkgs; do
    (cd "$dir" && cargo clean -p "$pkg" 2>/dev/null || true)
  done
  after="$(du -sh "$dir/target" | cut -f1)"
  echo "prune-target: $dir/target $before -> $after"
}

case "${1:-}" in
  "")
    clean_workspace_crates "$ROOT"
    clean_workspace_crates "$ROOT/crates/desktop"
    ;;
  auto)
    shift
    auto_prune "$@"
    ;;
  stale)
    days="${2:-3}"
    if [[ ! "$days" =~ ^[0-9]+$ ]]; then
      echo "prune-target: stale days must be a non-negative integer (got '$days')" >&2
      exit 2
    fi
    secs=$((days * 86400))
    RUSHDINO_NO_AUTO_PRUNE=0 \
      RUSHDINO_PRUNE_MIN_INTERVAL=0 \
      RUSHDINO_PRUNE_KEEP_HASHES=1 \
      RUSHDINO_PRUNE_RECENT_SECS="$secs" \
      RUSHDINO_PRUNE_INCREMENTAL_SECS="$secs" \
      auto_prune --target both
    ;;
  --all)
    cargo clean
    (cd "$ROOT/crates/desktop" && cargo clean)
    ;;
  -h | --help)
    sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//'
    ;;
  *)
    echo "usage: $0 [auto [--quiet] [--target root|desktop|both] | stale [days] | --all]" >&2
    exit 2
    ;;
esac
