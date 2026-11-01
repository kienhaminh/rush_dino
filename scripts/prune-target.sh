#!/usr/bin/env bash
# Remove every build of the workspace crates from target/; third-party artifacts stay.
#
#   scripts/prune-target.sh              prune this checkout's target/ now
#   scripts/prune-target.sh stale        remove workspace crates' target/debug/deps artifacts
#                                        older than PRUNE_STALE_DAYS (default 3, 0 = off)
#                                        that the workspace build no longer uses
#   scripts/prune-target.sh install      prune after each merge, checkout or rebase that changes Cargo.lock
#   scripts/prune-target.sh hook <name>  entry point for the installed git hooks
set -euo pipefail

ROOT="$(git rev-parse --show-toplevel)"
cd "$ROOT"

NULL_SHA=0000000000000000000000000000000000000000
HOOKS=(post-checkout post-merge post-rewrite)

lock_changed() {
  local status=0
  git diff --quiet "$1" "$2" -- Cargo.lock 2>/dev/null || status=$?
  [[ "$status" == 1 ]]
}

build_running() {
  local lock="$1/.cargo-lock"
  [[ -e "$lock" ]] || return 1
  ! perl -MFcntl=:flock -e 'open(my $f, "<", $ARGV[0]) or exit 0; exit(flock($f, LOCK_EX | LOCK_NB) ? 0 : 1)' "$lock"
}

prune() {
  [[ -d target ]] || return 0
  local packages=() name
  while IFS= read -r name; do
    packages+=(-p "$name")
  done < <(RUSTC_WRAPPER="" cargo metadata --frozen --no-deps --format-version 1 |
    python3 -c 'import json, sys; print("\n".join(p["name"] for p in json.load(sys.stdin)["packages"]))')
  if ((${#packages[@]} == 0)); then
    echo "prune-target: cargo metadata failed; Cargo.lock may need a build first" >&2
    return 1
  fi

  local before profile dir
  before="$(du -sh target | cut -f1)"
  for profile in dev release; do
    dir=target/debug
    [[ "$profile" == release ]] && dir=target/release
    [[ -d "$dir" ]] || continue
    if build_running "$dir"; then
      echo "prune-target: a build is using $dir; run scripts/prune-target.sh when it finishes" >&2
      continue
    fi
    RUSTC_WRAPPER="" cargo clean --frozen --quiet --profile "$profile" "${packages[@]}"
  done
  echo "prune-target: target/ $before -> $(du -sh target | cut -f1)"
}

# A unit's artifacts share its `-<16 hex>` suffix; the build's own list names one file per
# unit it uses, so siblings (.o, .d, .dSYM) of a used unit stay too. Only workspace crates'
# units are candidates: third-party ones that test, check or clippy alone use keep their old
# mtimes while in use, since cargo never rewrites a fresh unit.
prune_stale() {
  local days="${PRUNE_STALE_DAYS:-3}" deps=target/debug/deps
  [[ "$days" == 0 || ! -d "$deps" ]] && return 0
  if [[ ! "$days" =~ ^[0-9]+([.][0-9]+)?$ ]]; then
    echo "prune-target: PRUNE_STALE_DAYS must be a number of days, not '$days'" >&2
    return 1
  fi
  if build_running target/debug; then
    echo "prune-target: a build is using target/debug; skipping stale pruning" >&2
    return 0
  fi
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' EXIT
  if ! cargo build --workspace --quiet --message-format=json >"$tmp/artifacts" 2>/dev/null ||
    ! RUSTC_WRAPPER="" cargo metadata --frozen --no-deps --format-version 1 >"$tmp/metadata" 2>/dev/null; then
    echo "prune-target: could not list the build's artifacts; keeping target/debug/deps" >&2
    return 1
  fi
  python3 - "$deps" "$days" "$tmp/artifacts" "$tmp/metadata" target/debug/.cargo-lock <<'PY'
import fcntl, json, os, re, shutil, sys, time

deps, days, artifacts, metadata, lock = sys.argv[1], float(sys.argv[2]), *sys.argv[3:]
suffix = re.compile(r"-([0-9a-f]{16})(?:\.|$)")
used = set()
with open(artifacts) as lines:
    for line in lines:
        message = json.loads(line) if line.startswith("{") else {}
        if message.get("reason") == "compiler-artifact":
            used.update(m.group(1) for f in message["filenames"] if (m := suffix.search(os.path.basename(f))))
if not used:
    sys.exit("prune-target: the build listed no artifacts; keeping target/debug/deps")

LIB_KINDS = {"lib", "rlib", "dylib", "cdylib", "staticlib", "proc-macro"}
names, libs = set(), set()
for package in json.load(open(metadata))["packages"]:
    for target in package["targets"]:
        name = target["name"].replace("-", "_")
        names.add(name)
        if LIB_KINDS & set(target["kind"]):
            libs.add(name)

def workspace_unit(stem):
    return stem in names or (stem.startswith("lib") and stem[3:] in libs)

# Hold cargo's build lock while deleting, so a build that starts meanwhile waits for us.
held = os.open(lock, os.O_RDWR | os.O_CREAT)
try:
    fcntl.flock(held, fcntl.LOCK_EX | fcntl.LOCK_NB)
except BlockingIOError:
    print("prune-target: a build is using target/debug; skipping stale pruning", file=sys.stderr)
    sys.exit(0)

cutoff, freed = time.time() - days * 86400, 0
for entry in os.scandir(deps):
    m = suffix.search(entry.name)
    if not m or m.group(1) in used or not workspace_unit(entry.name[: m.start()]):
        continue
    if entry.stat(follow_symlinks=False).st_mtime > cutoff:
        continue
    if entry.is_dir(follow_symlinks=False):
        freed += sum(os.path.getsize(os.path.join(d, f)) for d, _, fs in os.walk(entry.path) for f in fs)
        shutil.rmtree(entry.path)
    else:
        freed += entry.stat(follow_symlinks=False).st_size
        os.unlink(entry.path)
if freed:
    print(f"prune-target: removed {freed / 2**30:.1f} GiB of stale workspace artifacts from {deps}")
PY
}

install_hooks() {
  local dir name file
  dir="$(git rev-parse --git-path hooks)"
  mkdir -p "$dir"
  for name in "${HOOKS[@]}"; do
    file="$dir/$name"
    if [[ -e "$file" ]] && grep -qF prune-target.sh "$file"; then
      continue
    fi
    [[ -e "$file" ]] || printf '#!/bin/sh\n' >"$file"
    printf 's="$(git rev-parse --show-toplevel)/scripts/prune-target.sh"; [ -x "$s" ] && "$s" hook %s "$@" || true\n' "$name" >>"$file"
    chmod +x "$file"
  done
  echo "prune-target: hooks installed in $dir (shared by every worktree)"
}

run_hook() {
  local name="$1"
  shift
  case "$name" in
    post-checkout)
      [[ "${3:-0}" == 1 && "$1" != "$NULL_SHA" ]] && lock_changed "$1" "$2" && prune
      ;;
    post-merge)
      lock_changed ORIG_HEAD HEAD && prune
      ;;
    post-rewrite)
      [[ "${1:-}" == rebase ]] && lock_changed ORIG_HEAD HEAD && prune
      ;;
  esac
  return 0
}

case "${1:-}" in
  "") prune ;;
  stale) prune_stale ;;
  install) install_hooks ;;
  hook) shift; run_hook "$@" ;;
  *) echo "usage: $0 [stale | install | hook <name> <args>...]" >&2; exit 2 ;;
esac
