#!/usr/bin/env bash
set -uo pipefail
if [[ ${1:-} != s1 || $# != 1 ]]; then
  echo 'usage: scripts/check-always-on.sh s1' >&2
  exit 2
fi
export PATH="$PWD/target/debug:$PATH"
failed=''
check() {
  local name=$1 package=$2 target=$3 exact=$4 log
  log=$(mktemp)
  if cargo test -p "$package" "$target" "$exact" -- --exact >"$log" 2>&1 && grep -q '^test result: ok\. 1 passed; 0 failed;' "$log"; then
    echo "PASS $name" >&2
  else
    echo "FAIL $name" >&2
    [[ -n $failed ]] || failed=$name
  fi
  rm -f "$log"
}
check claimed_approval_merged_into_checkpoint_is_not_left_resumable rushdino-agent --lib approval_checkpoint::tests::claimed_approval_merged_into_checkpoint_is_not_left_resumable
check restart_after_claimed_approval_settles_run rushdino-server '--test=it' claimed_approval_recovery::restart_after_claimed_approval_settles_run
check claimed_plus_pending_approval_still_resumes rushdino-agent --lib approval_checkpoint::tests::claimed_plus_pending_approval_still_resumes
if [[ -n $failed ]]; then
  echo "FAIL s1: $failed"
  exit 1
fi
echo 'PASS s1'
