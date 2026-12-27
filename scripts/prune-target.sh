#!/usr/bin/env bash
# Remove every build of the workspace crates from target/; third-party artifacts stay.
#
#   scripts/prune-target.sh              prune this checkout's target/ now
#   scripts/prune-target.sh stale        prune superseded debug units in both workspaces
#                                        older than PRUNE_STALE_DAYS (default 3, 0 = off)
#                                        above PRUNE_ROOT_GIB=10 / PRUNE_DESKTOP_GIB=15 (0 disables)
#   scripts/prune-target.sh auto         same check at most once daily per modern target
#   scripts/prune-target.sh stale --dry-run  report candidates and bytes without deleting
#   scripts/prune-target.sh run <command...> hold a managed execution lease, then prune on success
#   scripts/prune-target.sh install      install pruning hooks shared by all worktrees
#   scripts/prune-target.sh hook <name>  entry point for the installed git hooks
set -euo pipefail

CALLER_DIR="$PWD"
SELF="$(cd "$(dirname "$0")" && pwd)/$(basename "$0")"
ROOT="$(git rev-parse --show-toplevel)"
cd "$ROOT"

# Serialize managed execution (including test binaries) with cleanup. Cargo's lock
# alone covers compilation, not the entire lifetime of `cargo test`.
if [[ "${1:-}" != install && "${RUSHDINO_ARTIFACT_LEASE:-}" != "$PPID" ]]; then
  exec python3 - "$SELF" "$CALLER_DIR" "$@" 3<&0 <<'PY'
import fcntl, os, pathlib, subprocess, sys

script, cwd, *args = sys.argv[1:]
target = pathlib.Path("target")
if target.is_symlink():
    sys.exit("prune-target: refusing a symlinked target directory")
target.mkdir(exist_ok=True)
fd = os.open(target / ".rushdino-artifact-lock", os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW, 0o600)
try:
    fcntl.flock(fd, fcntl.LOCK_EX | (0 if args[:1] == ["run"] else fcntl.LOCK_NB))
except BlockingIOError:
    print("prune-target: managed build/test is running; skipping cleanup", file=sys.stderr)
    sys.exit(0)
# Only this coordinator owns the descriptor; detached tools must not retain it.
# The marker admits its immediate command, not that command's descendants.
env = {**os.environ, "RUSHDINO_ARTIFACT_LEASE": str(os.getpid())}
if args[:1] == ["run"]:
    if len(args) < 2:
        sys.exit("prune-target: run requires a command")
    rc = subprocess.call(args[1:], cwd=cwd, env=env, stdin=3)
    if rc == 0:
        try:
            subprocess.call(["bash", script, "auto"], env=env, stdout=sys.stderr)
        except OSError as error:
            print(f"prune-target: cleanup failed; keeping command status ({error})", file=sys.stderr)
else:
    rc = subprocess.call(["bash", script, *args], env=env)
sys.exit(rc if rc >= 0 else 128 - rc)
PY
fi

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
  if [[ -L target || -L target/debug || -L target/release ]]; then
    echo "prune-target: refusing symlinked build directories" >&2
    return 1
  fi
  local packages=() name
  while IFS= read -r name; do
    packages+=(-p "$name")
  done < <(RUSTC_WRAPPER="" cargo metadata --frozen --no-deps --format-version 1 |
    python3 -c 'import json, sys; print("\n".join(p["name"] for p in json.load(sys.stdin)["packages"]))')
  if ((${#packages[@]} == 0)); then
    echo "prune-target: cargo metadata failed; Cargo.lock may need a build first" >&2
    return 1
  fi

  local before profile dir child
  before="$(du -sh target | cut -f1)"
  for profile in dev release; do
    dir=target/debug
    [[ "$profile" == release ]] && dir=target/release
    [[ -d "$dir" ]] || continue
    for child in deps .fingerprint build incremental; do
      if [[ -L "$dir/$child" ]]; then
        echo "prune-target: refusing symlinked $dir/$child" >&2
        return 1
      fi
    done
    if build_running "$dir"; then
      echo "prune-target: a build is using $dir; run scripts/prune-target.sh when it finishes" >&2
      continue
    fi
    RUSTC_WRAPPER="" cargo clean --frozen --quiet --target-dir "$ROOT/target" --profile "$profile" "${packages[@]}"
  done
  echo "prune-target: target/ $before -> $(du -sh target | cut -f1)"
}

# Older Cargo layouts: only orphan dep-info without a live fingerprint.
prune_stale() {
  local days="${PRUNE_STALE_DAYS:-3}" deps=target/debug/deps
  [[ "$days" =~ ^0+([.]0+)?$ ]] && return 0
  if [[ ! "$days" =~ ^[0-9]+([.][0-9]+)?$ ]]; then
    echo "prune-target: PRUNE_STALE_DAYS must be a number of days, not '$days'" >&2
    return 1
  fi
  case "${1:-}" in
    ""|--dry-run|auto) ;;
    *) echo "prune-target: expected stale [--dry-run]" >&2; return 2 ;;
  esac
  if [[ -d target/debug/build || -d crates/desktop/target/debug/build ]]; then
    python3 "$(dirname "$SELF")/prune_cargo.py" "$days" "${1:-}"
  fi
  [[ -d "$deps" && ! -e target/debug/.cargo-build-lock ]] || return 0
  python3 - "$deps" "$days" "${1:-}" <<'PY'
import fcntl, json, os, pathlib, re, shutil, subprocess, sys, time

deps, days, option = pathlib.Path(sys.argv[1]), float(sys.argv[2]), sys.argv[3]
if option not in ("", "--dry-run", "auto"):
    sys.exit("prune-target: expected stale [--dry-run]")
profile = deps.parent
fingerprints = profile / ".fingerprint"
if any(path.is_symlink() for path in (pathlib.Path("target"), profile, deps, fingerprints)):
    sys.exit("prune-target: refusing symlinked build directories")
held = os.open(profile / ".cargo-lock", os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW, 0o600)
try:
    fcntl.flock(held, fcntl.LOCK_EX | fcntl.LOCK_NB)
except BlockingIOError:
    print("prune-target: a build is using target/debug; skipping stale pruning", file=sys.stderr)
    sys.exit(0)

# Metadata does not compile. A failure or unknown ownership must leave artifacts intact.
try:
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--frozen", "--no-deps", "--format-version", "1"],
        env={**os.environ, "RUSTC_WRAPPER": ""}, stderr=subprocess.DEVNULL,
    ))
    members = set(metadata["workspace_members"])
    sources = {}
    for package in metadata["packages"]:
        if package["id"] not in members:
            continue
        for target in package["targets"]:
            name = target["name"].replace("-", "_")
            sources.setdefault(name, set()).add(str(pathlib.Path(target["src_path"]).resolve()))
except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
    sys.exit(f"prune-target: could not establish workspace ownership; keeping artifacts ({error})")

suffix = re.compile(r"-([0-9a-f]{16})(?:\.|$)")
live = {entry.name.rsplit("-", 1)[-1] for entry in fingerprints.iterdir()} if fingerprints.exists() else set()
units = {}
for entry in os.scandir(deps):
    m = suffix.search(entry.name)
    if not m:
        continue
    stem = entry.name[:m.start()]
    name = stem[3:] if stem.startswith("lib") and stem[3:] in sources else stem
    if name in sources:
        units.setdefault((name, m.group(1)), []).append(pathlib.Path(entry.path))

def tree_size(path):
    if path.is_symlink():
        raise ValueError("symlink")
    stat = path.stat()
    if stat.st_mtime > cutoff:
        raise ValueError("recent artifact")
    if path.is_dir():
        return sum(tree_size(child) for child in path.iterdir())
    if not path.is_file() or stat.st_mode & 0o111 or stat.st_nlink != 1:
        raise ValueError("executable, hardlink or special file")
    return stat.st_size

cutoff, freed, count = time.time() - days * 86400, 0, 0
candidates = []
for (name, unit), paths in units.items():
    if unit in live:
        continue
    if any(path.suffix not in {".rlib", ".rmeta", ".d", ".o", ".dSYM"} for path in paths):
        continue
    dep_info = deps / f"{name}-{unit}.d"
    try:
        size = sum(tree_size(path) for path in paths)
        # Match a complete dependency token, not a crate-name substring. Unknown
        # dep-info syntax (including escaped paths) is retained conservatively.
        tokens = {str(pathlib.Path(token).resolve()) for token in dep_info.read_text().split()
                  if not token.endswith(":") and "\\" not in token}
        if not tokens.intersection(sources[name]):
            continue
    except (OSError, ValueError):
        continue
    candidates.extend(paths)
    freed += size
    count += 1

if option != "--dry-run":
    for path in candidates:
        shutil.rmtree(path) if path.is_dir() else path.unlink()
action = "would remove" if option == "--dry-run" else "removed"
print(f"prune-target: {action} {count} orphan workspace units, {freed} bytes from {deps}")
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
      [[ "${3:-0}" == 1 && "$1" != "$NULL_SHA" ]] && lock_changed "$1" "$2" && prune_stale auto
      ;;
    post-merge)
      lock_changed ORIG_HEAD HEAD && prune_stale auto
      ;;
    post-rewrite)
      [[ "${1:-}" == rebase ]] && lock_changed ORIG_HEAD HEAD && prune_stale auto
      ;;
  esac
  return 0
}

case "${1:-}" in
  "") prune ;;
  auto) prune_stale auto ;;
  stale) shift; prune_stale "$@" ;;
  install)
    if [[ $# != 1 ]]; then
      echo "usage: $0 install" >&2
      exit 2
    fi
    install_hooks ;;
  hook) shift; run_hook "$@" ;;
  *) echo "usage: $0 [stale | install | hook <name> <args>...]" >&2; exit 2 ;;
esac
