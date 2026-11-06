#!/usr/bin/env bash
set -uo pipefail
if [[ $# != 1 ]]; then echo 'usage: scripts/check-always-on.sh <slice>' >&2; exit 2; fi
export PATH="${CARGO_TARGET_DIR:-$PWD/target}/debug:$PATH"
failed=''
passes() {
  local log status
  log=$(mktemp)
  cargo test -p "$1" "$2" "$3" -- --exact >"$log" 2>&1 && grep -q '^test result: ok\. 1 passed; 0 failed;' "$log"
  status=$?
  rm -f "$log"
  return "$status"
}
report() {
  if "${@:2}"; then echo "PASS $1"; else echo "FAIL $1"; failed=1; fi
}
s4_existing() {
  passes rushdino-server --test=it delegation_order::two_delegations_to_one_teammate_do_not_overlap &&
    passes rushdino-agent --lib tools::delegate_to_agent::tests::respects_max_delegation_depth
}
case "$1" in
  s4)
    report 'AC1 nested same-teammate calls do not overlap' passes rushdino-server --test=it delegation_order::nested_same_teammate_calls_do_not_overlap
    report 'AC2 nested self-delegation fails fast' passes rushdino-server --test=it delegation_order::self_nested_delegation_fails_fast
    report 'AC3 existing serialization and depth tests stay green' s4_existing
    ;;
  *) echo 'usage: scripts/check-always-on.sh <slice>' >&2; exit 2 ;;
esac
[[ -z $failed ]]
