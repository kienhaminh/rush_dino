#!/usr/bin/env bash
set -uo pipefail
if [[ $# != 1 ]]; then echo 'usage: scripts/check-always-on.sh <slice>' >&2; exit 2; fi
export PATH="${CARGO_TARGET_DIR:-$PWD/target}/debug:$PATH"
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
    # The wrapped-wait regression invokes the CLI against its disposable server.
    if ! cargo build -q -p rushdino-cli --bin rushdino; then
      failed=cli_build
    fi
    check implicit_temp_serialization_and_workspace_only_parallelism rushdino-agent --lib seatbelt::tests::shells_with_implicit_temp_access_serialize_but_workspace_only_shells_do_not
    check temp_lock_release rushdino-agent --lib seatbelt::tests::temp_write_scope_is_released_after_failure_timeout_and_cancellation
    check detached_temp_writers rushdino-server '--test=it' temp_write_scope::detached_workers_serialize_implicit_temp_writes_and_release_on_cancel
    check run_wait_preserves_shell_progress rushdino-server '--test=it' temp_write_scope::main_run_wait_releases_temp_for_target_shell_and_preserves_visibility
    check the_same_write_scope_is_serialized_and_another_scope_is_not rushdino-agent --lib tools::delegate_to_agent::tests::the_same_write_scope_is_serialized_and_another_scope_is_not
    ;;
  s4)
    check 'AC1 nested same-teammate calls do not overlap' rushdino-server '--test=it' delegation_order::nested_same_teammate_calls_do_not_overlap
    check 'AC2 nested self-delegation fails fast' rushdino-server '--test=it' delegation_order::self_nested_delegation_fails_fast
    check 'AC3 existing serialization stays green' rushdino-server '--test=it' delegation_order::two_delegations_to_one_teammate_do_not_overlap
    check 'AC3 existing depth limit stays green' rushdino-agent --lib tools::delegate_to_agent::tests::respects_max_delegation_depth
    ;;
  h2)
    check crash_between_claim_and_durable_launch_is_unknown_not_lost rushdino-server '--test=it' claimed_approval_recovery::crash_between_claim_and_durable_launch_is_unknown_not_lost
    check repeated_restarts_keep_one_approval_root rushdino-server '--test=it' claimed_approval_recovery::repeated_restarts_keep_one_approval_root
    ;;
  h3)
    # The H3 tests run the `rushdino` CLI, which `cargo test -p rushdino-server` does not build.
    if ! cargo build -q -p rushdino-cli --bin rushdino; then
      failed=cli_build
    fi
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
