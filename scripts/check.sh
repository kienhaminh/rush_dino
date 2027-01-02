#!/usr/bin/env bash
# Pre-merge verification gate for RushDino.
#
#   scripts/check.sh [fast|full] [--base <ref>]
#   scripts/check.sh focus <crate-directory|desktop|scripts> [--lib] [test-substring]
set -uo pipefail

level=fast base="" focus="" filter="" lib=""
if [[ "${1:-}" == focus ]]; then
  level=focus
  focus="${2:-}"
  shift 2 2>/dev/null || { echo "check: focus needs a target" >&2; exit 2; }
  if [[ "${1:-}" == --lib ]]; then
    lib=--lib
    shift
  fi
  filter="${1:-}"
  if (( $# > 1 )) || [[ ! "$focus" =~ ^[a-z][a-z0-9_-]*$ ||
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
    -h | --help) sed -n '2,5p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) printf 'check: unexpected argument: %s\n' "$1" >&2; exit 2 ;;
  esac
done

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
cd "$root" || exit 2

if [[ "$level" == focus && "$focus" != scripts && ! -f "crates/$focus/Cargo.toml" ]]; then
  echo "check: unknown crate: $focus" >&2
  exit 2
fi

export SCCACHE_CACHE_SIZE="${SCCACHE_CACHE_SIZE:-8G}"
if [[ -z "${RUSTC_WRAPPER+set}" ]]; then
  if command -v sccache >/dev/null 2>&1 && sccache --show-stats >/dev/null 2>&1; then
    export RUSTC_WRAPPER=sccache
  else
    export RUSTC_WRAPPER=""
  fi
fi
if [[ -z "${RUSTC_WRAPPER:-}" && -z "${CARGO_INCREMENTAL+set}" ]]; then
  export CARGO_INCREMENTAL=1
fi

tmp_home="$(mktemp -d "${TMPDIR:-/tmp}/rushdino-check-home.XXXXXX")"
trap 'rm -rf "$tmp_home"' EXIT
export RUSHDINO_HOME="$tmp_home"

failed=()
run() {
  local name="$1"; shift
  echo "==> $name"
  if ! "$@"; then
    failed+=("$name")
  fi
}

run_cargo_test() {
  if [[ -z "${RUSHDINO_NO_NEXTEST:-}" ]] && cargo nextest --version >/dev/null 2>&1; then
    cargo nextest run "$@"
  else
    cargo test "$@"
  fi
}

run_scripts_tests() {
  python3 -c '
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import subprocess, sys

files = sorted(Path("scripts/tests").glob("test_*.py"))
if not files:
    sys.exit(0)

def run_one(path: Path) -> tuple[Path, int, str]:
    proc = subprocess.run(
        [sys.executable, "-m", "unittest", str(path)],
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    return path, proc.returncode, proc.stdout

failed = False
with ThreadPoolExecutor(max_workers=min(len(files), 8)) as pool:
    for path, code, out in pool.map(run_one, files):
        if code != 0:
            failed = True
            print(f"--- FAIL: {path} ---", file=sys.stderr)
            print(out, file=sys.stderr, end="")
        else:
            summary = next((line for line in reversed(out.splitlines()) if line.startswith("Ran ")), "")
            print(f"ok {path.name} ({summary})" if summary else f"ok {path.name}")
sys.exit(1 if failed else 0)
'
}

package_for_dir() {
  sed -n 's/^name = "\([^"]*\)"/\1/p' "crates/$1/Cargo.toml" | head -n 1
}

if [[ "$level" == focus ]]; then
  if [[ "$focus" == scripts ]]; then
    if [[ -n "$filter" ]]; then
      run "scripts ($filter)" python3 -m unittest "scripts/tests/${filter%.py}.py"
    else
      run "scripts" run_scripts_tests
    fi
  elif [[ "$focus" == desktop ]]; then
    run "fmt (desktop)" bash -c 'cd crates/desktop && cargo fmt --all -- --check'
    run "clippy (desktop)" bash -c 'cd crates/desktop && ../../scripts/clippy.sh --locked --all-targets'
    if [[ -n "$lib" ]]; then
      args=(--lib)
    else
      args=(--lib --tests)
    fi
    [[ -n "$filter" ]] && args+=("$filter")
    run "test (desktop)" bash -c 'cd crates/desktop && cargo test "$@"' _ "${args[@]}"
  else
    pkg="$(package_for_dir "$focus")"
    run "fmt" cargo fmt --all -- --check
    if [[ -n "$lib" ]]; then
      run "clippy ($pkg --lib)" ./scripts/clippy.sh --locked -p "$pkg" --lib
    else
      run "clippy ($pkg)" ./scripts/clippy.sh --locked -p "$pkg" --all-targets
    fi
    args=(-p "$pkg")
    if [[ -n "$lib" ]]; then
      args+=(--lib)
    else
      args+=(--lib --tests)
    fi
    [[ -n "$filter" ]] && args+=("$filter")
    run "test ($pkg)" run_cargo_test "${args[@]}"
  fi
else
  run "fmt (root)" cargo fmt --all -- --check
  run "fmt (desktop)" bash -c 'cd crates/desktop && cargo fmt --all -- --check'

  if [[ "$level" == full ]]; then
    run "clippy (workspace)" ./scripts/clippy.sh --workspace --all-targets --locked
    run "test (workspace)" run_cargo_test --workspace --lib --tests
    run "clippy (desktop)" bash -c 'cd crates/desktop && ../../scripts/clippy.sh --locked --all-targets'
    run "test (desktop)" bash -c 'cd crates/desktop && cargo test --lib --tests'
    run "scripts" run_scripts_tests
  else
    ref="${base:-origin/dev}"
    merge_base="$(git merge-base HEAD "$ref" 2>/dev/null || git rev-parse HEAD~1 2>/dev/null || echo HEAD)"
    changed="$( (git diff --name-only "$merge_base"; git ls-files --others --exclude-standard) | sort -u )"
    all_ws=0 desktop=0 scripts_changed=0
    pkgs=()
    while IFS= read -r path; do
      [[ -n "$path" ]] || continue
      case "$path" in
        Cargo.toml | Cargo.lock | rust-toolchain.toml | clippy.toml) all_ws=1 ;;
        crates/desktop/* | DESIGN_RULES.md) desktop=1 ;;
        scripts/*) scripts_changed=1 ;;
        crates/*/*)
          dir="${path#crates/}"; dir="${dir%%/*}"
          if [[ -f "crates/$dir/Cargo.toml" ]]; then
            pkg="$(package_for_dir "$dir")"
            if [[ " ${pkgs[*]:-} " != *" $pkg "* ]]; then
              pkgs+=("$pkg")
            fi
          fi
          ;;
      esac
    done <<<"$changed"

    if (( all_ws )); then
      run "clippy (workspace)" ./scripts/clippy.sh --workspace --all-targets --locked
      run "test (workspace)" run_cargo_test --workspace --lib --tests
    elif (( ${#pkgs[@]} > 0 )); then
      pkg_args=()
      for p in "${pkgs[@]}"; do pkg_args+=(-p "$p"); done
      run "clippy (${pkgs[*]})" ./scripts/clippy.sh --locked "${pkg_args[@]}" --all-targets
      run "test (${pkgs[*]})" run_cargo_test "${pkg_args[@]}" --lib --tests
    fi
    if (( desktop )); then
      run "clippy (desktop)" bash -c 'cd crates/desktop && ../../scripts/clippy.sh --locked --all-targets'
      run "test (desktop)" bash -c 'cd crates/desktop && cargo test --lib --tests'
    fi
    if (( scripts_changed )); then
      run "scripts" run_scripts_tests
    fi
  fi
fi

if (( ${#failed[@]} > 0 )); then
  printf 'check: FAILED: %s\n' "${failed[*]}" >&2
  exit 1
fi
[[ -x "$root/scripts/prune-target.sh" ]] && "$root/scripts/prune-target.sh" auto --quiet || true
echo "check: OK"
