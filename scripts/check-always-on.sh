#!/usr/bin/env bash
set -uo pipefail
if [[ $# != 1 ]]; then echo 'usage: scripts/check-always-on.sh <slice>' >&2; exit 2; fi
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
case "$1" in
  s1)
    check claimed_approval_merged_into_checkpoint_is_not_left_resumable rushdino-agent --lib approval_checkpoint::tests::claimed_approval_merged_into_checkpoint_is_not_left_resumable
    check restart_after_claimed_approval_settles_run rushdino-server '--test=it' claimed_approval_recovery::restart_after_claimed_approval_settles_run
    check claimed_plus_pending_approval_still_resumes rushdino-agent --lib approval_checkpoint::tests::claimed_plus_pending_approval_still_resumes
    ;;
  s2)
    check unrecorded_shell_runs_once_across_restart rushdino-agent --lib approval_checkpoint::tests::unrecorded_shell_runs_once_across_restart
    check in_flight_shell_without_receipt_is_unknown_and_not_rerun rushdino-agent --lib approval_checkpoint::tests::in_flight_shell_without_receipt_is_unknown_and_not_rerun
    ;;
  s3)
    check shells_in_different_workspaces_serialize_on_temp_scope rushdino-agent --lib tools::bash::tests::shells_in_different_workspaces_serialize_on_temp_scope
    check temp_paths_share_one_write_lock rushdino-agent --lib tools::bash::tests::temp_paths_share_one_write_lock
    check temp_lock_released_after_shell_failure rushdino-agent --lib tools::bash::tests::temp_lock_released_after_shell_failure
    check shells_without_temp_scope_run_in_parallel rushdino-agent --lib tools::bash::tests::shells_without_temp_scope_run_in_parallel
    check the_same_write_scope_is_serialized_and_another_scope_is_not rushdino-agent --lib tools::delegate_to_agent::tests::the_same_write_scope_is_serialized_and_another_scope_is_not
    ;;
  *) echo 'usage: scripts/check-always-on.sh <slice>' >&2; exit 2 ;;
esac
if [[ -n $failed ]]; then echo "FAIL $1: $failed"; exit 1; fi
echo "PASS $1"
