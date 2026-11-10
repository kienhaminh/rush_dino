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
    check temp_paths_share_one_write_lock rushdino-agent --lib tools::delegate_to_agent::tests::temp_paths_share_one_write_lock
    check temp_lock_released_after_shell_failure rushdino-agent --lib tools::delegate_to_agent::tests::temp_lock_released_after_shell_failure
    check the_same_write_scope_is_serialized_and_another_scope_is_not rushdino-agent --lib tools::delegate_to_agent::tests::the_same_write_scope_is_serialized_and_another_scope_is_not
    ;;
  h3)
    # The H3 tests run the `rushdino` CLI, which `cargo test -p rushdino-server` does not build.
    cargo build -q -p rushdino-cli --bin rushdino
    check child_runs_reach_terminal_state_after_parent_abort_or_restart rushdino-server '--test=it' delegate_child_run_lifecycle::child_runs_reach_terminal_state_after_parent_abort_or_restart
    check delegate_processes_stop_when_delegation_ends rushdino-server '--test=it' delegate_child_run_lifecycle::delegate_processes_stop_when_delegation_ends
    ;;
  h6)
    check parallel_delegations_get_separate_worktrees_and_branches rushdino-server '--test=it' delegation_worktrees::parallel_delegations_get_separate_worktrees_and_branches
    check worktree_list_shows_owner_branch_and_state rushdino-server '--test=it' delegation_worktrees::worktree_list_shows_owner_branch_and_state
    check delegation_worktree_cap_is_enforced rushdino-server '--test=it' delegation_worktrees::delegation_worktree_cap_is_enforced
    check gc_removes_only_clean_merged_delegation_worktrees rushdino-server '--test=it' delegation_worktrees::gc_removes_only_clean_merged_delegation_worktrees
    ;;
  *) echo 'usage: scripts/check-always-on.sh <slice>' >&2; exit 2 ;;
esac
if [[ -n $failed ]]; then echo "FAIL $1: $failed"; exit 1; fi
echo "PASS $1"
