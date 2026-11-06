#!/usr/bin/env bash
set -uo pipefail
if [[ $# != 1 ]]; then echo 'usage: scripts/check-always-on.sh <slice>' >&2; exit 2; fi
export PATH="$PWD/target/debug:$PATH"
failed=''
check() {
  local name=$1 package=$2 target=$3 exact=$4 log
  log=$(mktemp)
  if cargo test -p "$package" "$target" "$exact" -- --exact >"$log" 2>&1 && grep -q '^test result: ok\. 1 passed; 0 failed;' "$log"; then echo "PASS $name" >&2; else echo "FAIL $name" >&2; [[ -n $failed ]] || failed=$name; fi
  rm -f "$log"
}
case "$1" in
  s2)
    check unrecorded_shell_runs_once_across_restart rushdino-agent --lib approval_checkpoint::tests::unrecorded_shell_runs_once_across_restart
    check in_flight_shell_without_receipt_is_unknown_and_not_rerun rushdino-agent --lib approval_checkpoint::tests::in_flight_shell_without_receipt_is_unknown_and_not_rerun
    ;;
  *) echo 'usage: scripts/check-always-on.sh <slice>' >&2; exit 2 ;;
esac
if [[ -n $failed ]]; then echo "FAIL $1: $failed"; exit 1; fi
echo "PASS $1"
