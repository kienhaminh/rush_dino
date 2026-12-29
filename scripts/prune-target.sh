#!/usr/bin/env bash
# Remove every build of the workspace crates from target/; third-party artifacts stay.
#
#   scripts/prune-target.sh              prune this checkout's target/ now
#   scripts/prune-target.sh stale        prune stale debug/release units in both workspaces
#                                        older than PRUNE_STALE_DAYS (default 3, 0 = off)
#                                        above configured workspace budgets
#   scripts/prune-target.sh auto         same check at most once hourly per target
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
import fcntl, os, pathlib, signal, subprocess, sys

script, cwd, *args = sys.argv[1:]
target = pathlib.Path("target")
if target.is_symlink():
    sys.exit("prune-target: refusing a symlinked target directory")
target.mkdir(exist_ok=True)
fd = os.open(target / ".rushdino-artifact-lock", os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW, 0o600)

def defer():
    if os.environ.get("RUSHDINO_PRUNE_RETRY"):
        sys.exit(75)
    try:
        helper = pathlib.Path(script).with_name("prune_cargo.py")
        # A retry can coalesce simultaneous Server and Desktop requests.
        env = os.environ.copy()
        env.pop("RUSHDINO_PRUNE_WORKSPACE", None)
        subprocess.run([sys.executable, str(helper), "schedule"], check=True, env=env)
    except (OSError, subprocess.CalledProcessError) as exc:
        print(f"prune-target: retry unavailable ({exc})", file=sys.stderr)

try:
    fcntl.flock(fd, fcntl.LOCK_EX | (0 if args[:1] == ["run"] else fcntl.LOCK_NB))
except BlockingIOError:
    print("prune-target: managed build/test is running; skipping cleanup", file=sys.stderr)
    if args[:1] in (["auto"], ["hook"]):
        defer()
    sys.exit(0)
# Only this coordinator owns the descriptor; detached tools must not retain it.
# The marker admits its immediate command, not that command's descendants.
env = {**os.environ, "RUSHDINO_ARTIFACT_LEASE": str(os.getpid())}
if args[:1] == ["run"]:
    if len(args) < 2:
        sys.exit("prune-target: run requires a command")
    child = subprocess.Popen(args[1:], cwd=cwd, env=env, stdin=3)
    # check.sh supervises a separate process group. Let it finish shutting down
    # before releasing the artifact lock when the caller cancels a check.
    def forward(signum, frame):
        child.send_signal(signum)
    for sig in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, forward)
    rc = child.wait()
    if rc == 0:
        try:
            if subprocess.call(["bash", script, "auto"], env=env, stdout=sys.stderr) == 75:
                defer()
        except OSError as error:
            print(f"prune-target: cleanup failed; keeping command status ({error})", file=sys.stderr)
else:
    rc = subprocess.call(["bash", script, *args], env=env)
    if rc == 75 and args[:1] in (["auto"], ["hook"]):
        defer()
        rc = 0
sys.exit(rc if rc >= 0 else 128 - rc)
PY
fi

NULL_SHA=0000000000000000000000000000000000000000
HOOKS=(post-checkout post-merge post-rewrite)

lock_changed() {
  local status=0
  git diff --quiet "$1" "$2" -- Cargo.lock crates/desktop/Cargo.lock 2>/dev/null || status=$?
  [[ "$status" == 1 ]]
}

prune() {
  python3 "$(dirname "$SELF")/prune_cargo.py" manual-check || return $?
  local before profile dir
  before="$(du -sh target | cut -f1)"
  for profile in dev release; do
    dir=target/debug
    [[ "$profile" == release ]] && dir=target/release
    [[ -d "$dir" ]] || continue
    RUSTC_WRAPPER="" CARGO_BUILD_BUILD_DIR="$ROOT/target" cargo clean --frozen --quiet \
      --workspace --target-dir "$ROOT/target" --profile "$profile"
  done
  echo "prune-target: target/ $before -> $(du -sh target | cut -f1)"
}

prune_stale() {
  local days="${PRUNE_STALE_DAYS:-3}"
  [[ "$days" =~ ^0+([.]0+)?$ ]] && return 0
  if [[ ! "$days" =~ ^[0-9]+([.][0-9]+)?$ ]]; then
    echo "prune-target: PRUNE_STALE_DAYS must be a number of days, not '$days'" >&2
    return 1
  fi
  case "$#:${1:-}" in
    0:|1:--dry-run|1:auto) ;;
    *) echo "prune-target: expected stale [--dry-run]" >&2; return 2 ;;
  esac
  python3 "$(dirname "$SELF")/prune_cargo.py" "$days" "${1:-}"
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
  *) echo "usage: $0 [stale [--dry-run] | auto | run <command...> | install | hook <name> <args>...]" >&2; exit 2 ;;
esac
