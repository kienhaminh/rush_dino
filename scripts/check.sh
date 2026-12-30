#!/usr/bin/env bash
# The pre-merge gate: run it before merging into dev, or ask for it on a branch.
#
#   scripts/check.sh [fast|full] [--base <ref>]
#   scripts/check.sh --worktree <branch|commit> [fast|full] [--base <ref>] [--keep]
#
#   scripts/check.sh focus <crate-directory> [--lib] [test-substring]
#   scripts/check.sh focus scripts [test_module]
# focus: run fmt and Clippy before tests for one package, or check scripts.
#   Example: scripts/check.sh focus server --lib bot_tasks (skip integration binaries and CLI)
#   Script checks use isolated fixtures and can run while a gate is busy.
#
# fast (default, a few minutes on the Mac with a warm target/):
#   rustfmt check (workspace and desktop), workspace clippy with -D warnings, repo_rules,
#   then tests for what changed since the merge base with --base (default origin/dev):
#   each changed workspace crate, the desktop crate (clippy and tests) and scripts/tests.
#   A change to Cargo.toml, Cargo.lock or rust-toolchain.toml tests the whole workspace.
#   A change to DESIGN_RULES.md runs the desktop checks (their lints read it).
# full (nightly or on demand): everything in fast, plus every workspace test, desktop clippy
#   and tests, script tests and syntax, whatever changed, and a dead code report (never fails).
#
# In fast/full every step runs even after one fails; the summary lists what failed and the exit code is
# non-zero. Tests get a disposable RUSHDINO_HOME, so nothing here reads or writes ~/.rushdino.
set -uo pipefail

original_args=("$@")
level=fast base="" focus="" filter="" lib="" worktree_ref="" keep=0
if [[ "${1:-}" == focus ]]; then
  level=focus
  focus="${2:-}"
  shift 2 2>/dev/null || { echo "check: focus needs a target" >&2; exit 2; }
  if [[ "${1:-}" == --lib ]]; then
    lib=--lib
    shift
  fi
  filter="${1:-}"
  if (( $# > 1 )) || [[ ! "$focus" =~ ^[a-z][a-z0-9_-]*$ || "$focus" == workspace-hack ||
      "$filter" == -* || ( "$focus" == scripts && -n "$lib" ) ]]; then
    echo 'usage: scripts/check.sh focus <crate-directory|desktop|scripts> [--lib] [test-substring]' >&2
    exit 2
  fi
  shift "$#"
fi
while (($#)); do
  case "$1" in
    fast | full) level="$1"; shift ;;
    --base) base="${2:?--base needs a ref}"; shift 2 ;;
    --worktree) worktree_ref="${2:?--worktree needs a branch or commit}"; shift 2 ;;
    --keep) keep=1; shift ;;
    -h | --help) sed -n '2,/^set -/ { /^#/p; }' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) printf 'check: unexpected argument: %s\n' "$1" >&2; exit 2 ;;
  esac
done

if (( keep )) && [[ -z "$worktree_ref" ]]; then
  echo "check: --keep requires --worktree <branch|commit>" >&2
  exit 2
fi

if [[ -n "$worktree_ref" ]]; then
  here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
  source "$here/worktree/lib.sh"
  root="$(repo_root)"
  cd "$root" || exit 2
  git fetch --quiet origin || log "fetch failed; using local refs"
  sha="$(git rev-parse --verify --quiet "origin/$worktree_ref^{commit}" \
    || git rev-parse --verify --quiet "$worktree_ref^{commit}")" \
    || die "$worktree_ref is neither a branch on origin nor a commit"
  branch="check/${sha:0:12}"

  path="$("$here/worktree/create.sh" "$branch" --base "$sha" | tail -n 1)"
  cleanup_worktree() {
    if ((keep)); then
      log "kept $path"
    else
      "$here/worktree/remove.sh" "$branch" --confirm-disposable --force --delete-branch --into "$sha"
    fi
  }
  trap cleanup_worktree EXIT

  log "checking $worktree_ref at ${sha:0:12} in $path"
  wt_args=("$level")
  [[ -n "$base" ]] && wt_args+=(--base "$base")
  status=0
  "$path/scripts/check.sh" "${wt_args[@]}" || status=$?
  exit "$status"
fi

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
cd "$root" || exit 2

if [[ "$level" == focus && "$focus" != scripts && ! -f "crates/$focus/Cargo.toml" ]]; then
  echo "check: unknown crate: $focus" >&2
  exit 2
fi

# Serialize gates in linked worktrees: separate Cargo target directories otherwise allow each
# check to consume its full CPU and RAM budget. The supervising process holds the lock.
if [[ "$focus" != scripts && -z "${RUSHDINO_CHECK_LOCKED:-}" ]]; then
  # Acquire the checkout lease before the repository lock, even for wrapped checks.
  # Seed first because the lease creates target/ and seeding requires it to be absent.
  if [[ "${RUSHDINO_ARTIFACT_LEASE:-}" != "$PPID" ]]; then
    if [[ -f .git && -x .rushdino/hooks/worktree-setup ]]; then
      source scripts/worktree/lib.sh
      main_root="$(repo_root)" || exit 2
      RUSHDINO_WORKTREE_SOURCE="$main_root" RUSHDINO_WORKTREE="$root" .rushdino/hooks/worktree-setup --cache-only || exit 2
    fi
    exec "$root/scripts/prune-target.sh" run bash "$root/scripts/check.sh" ${original_args[@]+"${original_args[@]}"}
  fi
  common_dir="$(git rev-parse --git-common-dir)" || exit 2
  common_dir="$(cd "$common_dir" && pwd -P)" || exit 2
  export RUSHDINO_CHECK_LOCKED=1
  exec python3 -c '
import fcntl, hashlib, os, signal, subprocess, sys
key = hashlib.sha256(os.fsencode(sys.argv[1])).hexdigest()
path = "/tmp/rushdino-check-{}-{}.lock".format(os.getuid(), key)
fd = os.open(path, os.O_CREAT | os.O_RDWR | getattr(os, "O_NOFOLLOW", 0), 0o600)
try:
    fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
except BlockingIOError:
    print("check: waiting for other checks in this repository", flush=True)
    import time
    queued = time.monotonic()
    fcntl.flock(fd, fcntl.LOCK_EX)
    print(f"check: waited {time.monotonic() - queued:.1f}s for repository lock", flush=True)
child = subprocess.Popen(["bash"] + sys.argv[2:], start_new_session=True)
def forward(signum, frame):
    try:
        os.killpg(child.pid, signum)
    except ProcessLookupError:
        pass
for sig in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
    signal.signal(sig, forward)
status = child.wait()
sys.exit(status if status >= 0 else 128 - status)
' "$common_dir" "$root/scripts/check.sh" ${original_args[@]+"${original_args[@]}"}
fi
unset RUSHDINO_CHECK_LOCKED RUSHDINO_ARTIFACT_LEASE

# Tests make their own temp homes; this keeps a test that forgets away from the real one.
check_home="$(mktemp -d "${TMPDIR:-/tmp}/rushdino-check-home.XXXXXX")"
trap 'rm -rf "$check_home"' EXIT
export RUSHDINO_HOME="$check_home"

script_syntax() {
  local file ok=0
  for file in scripts/*.sh scripts/*/*.sh deploy/railway/entrypoint.sh; do
    bash -n "$file" || ok=1
  done
  return "$ok"
}

if [[ "$focus" == scripts ]]; then
  script_syntax || exit 1
  if [[ -n "$filter" ]]; then
    if [[ ! "$filter" =~ ^test_[a-z0-9_]+$ || ! -f "scripts/tests/$filter.py" ]]; then
      echo "check: unknown script test module: $filter" >&2
      exit 2
    fi
    python3 -m unittest discover -s scripts/tests -p "$filter.py"
    exit $?
  fi
  export RUSHDINO_SCRIPT_TEST_JOBS="${RUSHDINO_SCRIPT_TEST_JOBS:-${RUSHDINO_CHECK_JOBS:-}}"
  python3 scripts/run_script_tests.py
  exit $?
fi

export SCCACHE_CACHE_SIZE="${SCCACHE_CACHE_SIZE:-8G}"

# A machine-local wrapper may be installed but unable to contact its daemon in a sandbox.
if [[ -z "${RUSTC_WRAPPER+set}" && -z "${CARGO_BUILD_RUSTC_WRAPPER+set}" ]]; then
  if ! command -v sccache >/dev/null || ! sccache "$(command -v rustc)" -vV >/dev/null 2>&1; then
    printf 'check: sccache unavailable; building without it\n' >&2
    export RUSTC_WRAPPER=""
  elif [[ ! -f .cargo/config && ! -f .cargo/config.toml ]]; then
    export RUSTC_WRAPPER=sccache
  fi
fi

# Keep CPU and RAM headroom so the machine stays responsive during local runs.
ncpu="$(sysctl -n hw.ncpu 2>/dev/null || nproc 2>/dev/null || echo 4)"
default_jobs="$((ncpu / 2))"
((default_jobs < 2)) && default_jobs=2
((default_jobs > 6)) && default_jobs=6
check_jobs="${RUSHDINO_CHECK_JOBS:-$default_jobs}"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-$check_jobs}"

run_rust_tests() {
  if command -v cargo-nextest >/dev/null && [[ -z "${RUSHDINO_NO_NEXTEST:-}" ]]; then
    cargo nextest run --locked --no-fail-fast -j "$check_jobs" "$@" ${filter:+"$filter"}
  else
    cargo test --locked --no-fail-fast "$@" ${filter:+"$filter"} -- --test-threads="$check_jobs"
  fi
}

passed=() failed=() skipped=()
started=$SECONDS

step() {
  local name="$1" t0=$SECONDS
  shift
  printf '\n==> %s\n' "$name"
  if "$@"; then
    passed+=("$name ($((SECONDS - t0))s)")
  else
    failed+=("$name ($((SECONDS - t0))s)")
    printf '!!! %s failed\n' "$name"
  fi
}

skip() {
  skipped+=("$1: $2")
}

in_desktop() {
  (cd crates/desktop && "$@")
}

# Server integration tests start the shipped server through target/debug/rushdino; build it
# first so they never run an older binary left in target/.
build_cli() {
  cargo build --locked -p rushdino-cli --bin rushdino
}

if [[ "$level" == focus ]]; then
  lint_target=--all-targets
  if [[ -n "$lib" ]]; then lint_target=--lib; fi
  echo "check: focused checks for $focus ${lib:-all targets}${filter:+ (tests matching $filter)}"
  if [[ "$focus" == desktop ]]; then
    in_desktop cargo fmt -- --check &&
      in_desktop "$root/scripts/clippy.sh" --locked "$lint_target" &&
      in_desktop run_rust_tests ${lib:+"$lib"}
  else
    package="rushdino-$focus"
    cargo fmt -p "$package" -- --check &&
      "$root/scripts/clippy.sh" --locked "$lint_target" -p "$package" &&
      { [[ "$focus" != server || -n "$lib" ]] || build_cli; } &&
      run_rust_tests -p "$package" ${lib:+"$lib"}
  fi
  exit $?
fi

# --- What changed --------------------------------------------------------------------------

if [[ -z "$base" ]]; then
  base=origin/dev
  git rev-parse --verify --quiet "$base^{commit}" >/dev/null || base=dev
fi
if ! merge_base="$(git merge-base HEAD "$base" 2>/dev/null)"; then
  printf 'check: no merge base with %s; checking everything\n' "$base" >&2
  level=full
fi

changed_files() {
  git diff --name-only "$merge_base"
  git ls-files --others --exclude-standard
}

# Bash 3.2 (macOS /bin/bash): no associative arrays, and "${a[@]}" of an empty array trips
# `set -u`, so crate directories are a space-separated list.
crate_dirs=" " all_workspace=0 desktop=0 scripts=0
if [[ "$level" == full ]]; then
  all_workspace=1 desktop=1 scripts=1
else
  while IFS= read -r path; do
    case "$path" in
      Cargo.toml | Cargo.lock | rust-toolchain.toml | clippy.toml) all_workspace=1 ;;
      crates/desktop/* | DESIGN_RULES.md | landing/public/logos/* | landing/public/app-icon.png | landing/app/icon.png) desktop=1 ;;
      scripts/clippy.sh) desktop=1 scripts=1 ;;
      crates/catalog/*)
        for dir in agent dreaming server providers common; do
          if [[ "$crate_dirs" != *" $dir "* ]]; then
            crate_dirs="$crate_dirs$dir "
          fi
        done
        ;;
      crates/*/*)
        dir="${path#crates/}"
        dir="${dir%%/*}"
        if [[ -f "crates/$dir/Cargo.toml" && "$crate_dirs" != *" $dir "* ]]; then
          crate_dirs="$crate_dirs$dir "
        fi
        ;;
      scripts/*) scripts=1 ;;
    esac
  done < <(changed_files | sort -u)
fi

packages=""
for dir in $crate_dirs; do
  name="$(sed -n 's/^name = "\(.*\)"$/\1/p' "crates/$dir/Cargo.toml" | head -n 1)"
  [[ -n "$name" && "$name" != rushdino-workspace-hack ]] && packages="$packages $name"
done
packages="${packages# }"

printf 'check: %s against %s (merge base %s, jobs=%s)\n' \
  "$level" "$base" "${merge_base:-none}" "$check_jobs"
if ((all_workspace)); then
  printf 'check: workspace tests: all crates\n'
elif [[ -n "$packages" ]]; then
  printf 'check: workspace tests: %s\n' "$packages"
fi

# --- Environment notes ---------------------------------------------------------------------

git_version="$(git --version | sed -n 's/^git version \([0-9]*\)\.\([0-9]*\).*/\1 \2/p')"
read -r git_major git_minor <<<"${git_version:-0 0}"
if ((git_major < 2 || (git_major == 2 && git_minor < 44))); then
  printf 'check: warning: git %s.%s is older than 2.44; Space git tests need --no-lazy-fetch\n' \
    "$git_major" "$git_minor" >&2
fi

# --- Steps ---------------------------------------------------------------------------------

step "rustfmt (workspace)" cargo fmt --all -- --check
step "rustfmt (desktop)" in_desktop cargo fmt -- --check
step "clippy (workspace)" "$root/scripts/clippy.sh" --workspace --all-targets --locked
# Both nextest and cargo test include the repo_rules integration target in common.
if (( ! all_workspace )) && [[ "$crate_dirs" != *" common "* ]]; then
  step "repo rules" cargo test --locked -p rushdino-common --test repo_rules
else
  printf 'check: repo rules included in workspace tests (rushdino-common)\n'
fi

script_pid="" script_log="" script_t0=0
if ((scripts)) && { ((all_workspace)) || [[ -n "$packages" ]] || ((desktop)); }; then
  script_log="$(mktemp "${TMPDIR:-/tmp}/rushdino-script-tests.XXXXXX")"
  script_t0=$SECONDS
  RUSHDINO_SCRIPT_TEST_JOBS="$check_jobs" python3 scripts/run_script_tests.py >"$script_log" 2>&1 &
  script_pid=$!
fi

if ((all_workspace)); then
  step "build CLI" build_cli
  step "tests (workspace)" run_rust_tests --workspace
elif [[ -n "$packages" ]]; then
  [[ "$crate_dirs" == *" server "* ]] && step "build CLI" build_cli
  # shellcheck disable=SC2046 # one -p per package name; names have no spaces
  step "tests ($packages)" run_rust_tests $(printf -- '-p %s ' $packages)
else
  skip "workspace tests" "no workspace crate changed"
fi

if ((desktop)); then
  step "clippy (desktop)" in_desktop "$root/scripts/clippy.sh" --locked --all-targets
  step "tests (desktop)" in_desktop run_rust_tests
else
  skip "desktop clippy and tests" "crates/desktop did not change"
fi

if ((scripts)); then
  if [[ -n "$script_pid" ]]; then
    printf '\n==> script tests\n'
    if wait "$script_pid"; then
      cat "$script_log"
      passed+=("script tests ($((SECONDS - script_t0))s, overlapped)")
    else
      cat "$script_log"
      failed+=("script tests ($((SECONDS - script_t0))s, overlapped)")
      printf '!!! script tests failed\n'
    fi
    rm -f "$script_log"
  else
    step "script tests" env RUSHDINO_SCRIPT_TEST_JOBS="$check_jobs" python3 scripts/run_script_tests.py
  fi
  step "script syntax" script_syntax
else
  skip "script tests" "scripts/ did not change"
fi

# Dead code is a report, not a gate: its findings need a decision (remove, or list as reviewed in
# .config/deadcode.toml), and orphan-files reads target/, so it is exact only after full builds.
if [[ "$level" == full ]]; then
  printf '\n==> dead code (report only)\n'
  if python3 scripts/deadcode.py; then
    passed+=("dead code (report)")
  else
    skipped+=("dead code: findings above; not a gate failure")
  fi
fi

# --- Summary -------------------------------------------------------------------------------

printf '\n==> check %s summary (%ss)\n' "$level" "$((SECONDS - started))"
for item in ${passed[@]+"${passed[@]}"}; do printf '  ok    %s\n' "$item"; done
for item in ${skipped[@]+"${skipped[@]}"}; do printf '  skip  %s\n' "$item"; done
for item in ${failed[@]+"${failed[@]}"}; do printf '  FAIL  %s\n' "$item"; done
# These are shared server totals, not per-check deltas; never reset another build's counters.
if command -v sccache >/dev/null && [[ "${RUSTC_WRAPPER-${CARGO_BUILD_RUSTC_WRAPPER-sccache}}" == *sccache ]]; then
  sccache --show-stats 2>/dev/null | awk '/^Cache hits[[:space:]]+[0-9]/ || /^Cache misses[[:space:]]+[0-9]/ { print "  sccache " $0 " (shared total)" }' || true
fi
[[ -z "${failed[*]:-}" ]]
