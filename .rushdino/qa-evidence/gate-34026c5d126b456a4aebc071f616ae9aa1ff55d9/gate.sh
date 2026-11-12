#!/bin/bash
set -u
export PATH="$HOME/.cargo/bin:$HOME/.bun/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
export CARGO_TERM_COLOR=never
WT="/Users/kien.ha/Code/RushDino/.rushdino/worktrees/temp-write-lock"
EV="/Users/kien.ha/Code/RushDino/.rushdino/qa-evidence/gate-34026c5d126b456a4aebc071f616ae9aa1ff55d9"
EXPECT="34026c5d126b456a4aebc071f616ae9aa1ff55d9"
FLAKE="cli_approval_restart::cli_process_approval_resumes_shell_after_restart"
SUMMARY="$EV/summary.txt"
mkdir -p "$EV"
cd "$WT" || { echo "NO_TREE" | tee "$SUMMARY"; exit 1; }

ts() { date '+%Y-%m-%dT%H:%M:%S%z'; }
log() { printf '%s\n' "$*" | tee -a "$SUMMARY"; }

: > "$SUMMARY"
log "started $(ts)"
log "expect=$EXPECT"

HEAD=$(git rev-parse HEAD)
DIRTY=$(git status --porcelain --untracked-files=no | wc -l | tr -d ' ')
ORIGIN=$(git rev-parse origin/dev 2>/dev/null || echo missing)
MBASE=$(git merge-base HEAD origin/dev 2>/dev/null || echo missing)
log "pre head=$HEAD tracked_dirty=$DIRTY"
log "origin/dev=$ORIGIN merge-base=$MBASE"
if [ "$HEAD" != "$EXPECT" ]; then
  log "BLOCKED head mismatch"
  log "DONE"
  exit 2
fi
if [ "$DIRTY" != "0" ]; then
  log "BLOCKED tracked dirty"
  git status --porcelain --untracked-files=no | tee -a "$SUMMARY"
  log "DONE"
  exit 2
fi

git diff --stat origin/dev | tee -a "$SUMMARY"
ADDED_TESTS=$(python3 - << 'PYCOUNT'
import subprocess, re
diff = subprocess.check_output(["git", "diff", "origin/dev", "--", "*.rs"], text=True, errors="replace")
print(sum(1 for ln in diff.splitlines() if re.match(r"^\+\s*#\[(?:tokio::)?test", ln)))
PYCOUNT
)
MOCK_ADDED=$(python3 - << 'PYMOCK'
import subprocess, re
diff = subprocess.check_output(["git", "diff", "origin/dev"], text=True, errors="replace")
print(sum(1 for ln in diff.splitlines() if ln.startswith("+") and not ln.startswith("+++") and re.search(r"mock", ln, re.I)))
PYMOCK
)
log "added #[test]/#[tokio::test]: $ADDED_TESTS"
log "mock mentions added: $MOCK_ADDED"

pgrep -f "${WT}/target/.*rushdino-supervisor" > "$EV/sup-before.txt" 2>/dev/null || true
SUP_BEFORE=$(tr '\n' ' ' < "$EV/sup-before.txt")
SUP_BEFORE_N=$(grep -c . "$EV/sup-before.txt" 2>/dev/null || echo 0)
log "supervisor procs before: ${SUP_BEFORE_N:-0} [${SUP_BEFORE}]"

reap() {
  local label="$1"
  local pids left nleft n
  pids=$(pgrep -f "${WT}/target/.*rushdino-supervisor" || true)
  if [ -z "$pids" ]; then
    log "$label orphan supervisors from this tree: 0 []"
    log "$label after reap: 0"
    return 0
  fi
  n=$(printf '%s\n' "$pids" | grep -c .)
  log "$label orphan supervisors from this tree: $n [$(printf '%s' "$pids" | tr '\n' ' ')]"
  # shellcheck disable=SC2086
  kill $pids 2>/dev/null || true
  sleep 2
  left=$(pgrep -f "${WT}/target/.*rushdino-supervisor" || true)
  if [ -n "$left" ]; then
    # shellcheck disable=SC2086
    kill -9 $left 2>/dev/null || true
    sleep 1
    left=$(pgrep -f "${WT}/target/.*rushdino-supervisor" || true)
  fi
  if [ -z "$left" ]; then
    nleft=0
  else
    nleft=$(printf '%s\n' "$left" | grep -c .)
  fi
  log "$label after reap: $nleft"
}

summarize_ws() {
  local logf="$1"
  python3 - "$logf" << 'PYSUM'
import re, sys
path = sys.argv[1]
text = open(path, errors="replace").read()
passed = failed = ignored = aborted = 0
for m in re.finditer(r"test result: \S+\. (\d+) passed; (\d+) failed; (\d+) ignored", text):
    passed += int(m.group(1))
    failed += int(m.group(2))
    ignored += int(m.group(3))
for m in re.finditer(r"(\d+) aborted", text):
    aborted += int(m.group(1))
names = []
seen = set()
for n in re.findall(r"^test (.+?) \.\.\. FAILED$", text, re.M):
    if n not in seen:
        seen.add(n)
        names.append(n)
if names:
    print(f"pass={passed} fail={failed} ign={ignored} aborts={aborted} failed=[{' '.join(names)} ]")
else:
    print(f"pass={passed} fail={failed} ign={ignored} aborts={aborted} failed=[]")
results = len(re.findall(r"test result: ", text))
print(f"test_result_lines={results}")
PYSUM
}

WATCH_TESTS=(
  "tools::delegate_to_agent::tests::temp_lock_released_after_shell_failure"
  "tools::delegate_to_agent::tests::temp_paths_share_one_write_lock"
  "tools::delegate_to_agent::tests::the_same_write_scope_is_serialized_and_another_scope_is_not"
  "project_pm::an_interrupted_project_request_recovers_after_server_restart"
  "task_preparation::preparation_uses_responses_without_temperature_for_gpt_6"
  "caller_tokens::a_background_process_takes_owner_and_workspace_from_the_token_and_its_own_token_ends_with_it"
  "cli_approval_restart::cli_process_approval_resumes_shell_after_restart"
  "epoch_retention::epoch_retention_config_preview_cleanup_and_protection_contract"
  "delegate_child_run_lifecycle::child_runs_reach_terminal_state_after_parent_abort_or_restart"
  "delegate_child_run_lifecycle::delegate_processes_stop_when_delegation_ends"
)

watch_from() {
  local label="$1"
  local logf="$2"
  local name line
  for name in "${WATCH_TESTS[@]}"; do
    line=$(grep -F "test ${name} " "$logf" | tail -n 1 || true)
    if [ -n "$line" ]; then
      log "$label $line"
    else
      log "$label test ${name} ... NOT FOUND"
    fi
  done
}

for stage in s1 s2 s3 h3 h6; do
  lf="$EV/check-${stage}.log"
  t0=$(date +%s)
  bash scripts/check-always-on.sh "$stage" > "$lf" 2>&1
  rc=$?
  t1=$(date +%s)
  passc=$(grep -c PASS "$lf" || true)
  log "check-always-on ${stage} rc=$rc ${passc} PASS lines wall=$((t1-t0))s"
done

run_ws() {
  local n="$1"
  local lf="$EV/ws-${n}.log"
  local t0 t1 rc
  log "ws-${n} start $(ts)"
  t0=$(date +%s)
  cargo test --workspace --no-fail-fast > "$lf" 2>&1
  rc=$?
  t1=$(date +%s)
  log "ws-${n} rc=$rc $(summarize_ws "$lf")"
  log "ws-${n} wall=$((t1-t0))s finished $(ts)"
  watch_from "ws-${n}" "$lf"
  reap "ws-${n}"
  return 0
}

run_ws 1
run_ws 2

if grep -F "$FLAKE" "$SUMMARY" | grep -q 'FAILED'; then
  log "allowed flake failed in a workspace run; isolated 5x start $(ts)"
  for i in 1 2 3 4 5; do
    lf="$EV/flake-${i}.log"
    cargo test --workspace "$FLAKE" -- --exact --nocapture > "$lf" 2>&1
    rc=$?
    line=$(grep -F "test ${FLAKE} " "$lf" | tail -n 1 || true)
    log "flake-rerun-${i} rc=$rc ${line:-no-result-line}"
  done
  log "allowed flake isolated 5x done $(ts)"
fi

(
  cd "$WT/web"
  bun install --frozen-lockfile > "$EV/bun-install.log" 2>&1
  echo "bun-install rc=$?"
  bun run test > "$EV/bun-test-1.log" 2>&1
  echo "bun-test-1 rc=$?"
  bun run test > "$EV/bun-test-2.log" 2>&1
  echo "bun-test-2 rc=$?"
  bun run build > "$EV/bun-build.log" 2>&1
  echo "bun-build rc=$?"
) > "$EV/bun-rc.txt" 2>&1

parse_bun() {
  python3 - "$1" << 'PYBUN'
import re, sys
text = open(sys.argv[1], errors="replace").read()
pm = re.findall(r"(\d+)\s+pass(?:ed)?", text, re.I)
fm = re.findall(r"(\d+)\s+fail(?:ed)?", text, re.I)
p = pm[-1] if pm else "?"
f = fm[-1] if fm else "?"
print(f"{p} pass  {f} fail")
PYBUN
}

while read -r line; do log "$line"; done < "$EV/bun-rc.txt"
log "bun-test-1 $(parse_bun "$EV/bun-test-1.log")"
log "bun-test-2 $(parse_bun "$EV/bun-test-2.log")"

POST_HEAD=$(git rev-parse HEAD)
POST_DIRTY=$(git status --porcelain --untracked-files=no | wc -l | tr -d ' ')
log "post head=$POST_HEAD tracked_dirty=$POST_DIRTY"
if [ "$POST_HEAD" != "$EXPECT" ]; then
  log "BLOCKED post head mismatch"
fi
if [ "$POST_DIRTY" != "0" ]; then
  log "BLOCKED post tracked dirty"
  git status --porcelain --untracked-files=no | tee -a "$SUMMARY"
fi

rm -rf "$WT/target" "$WT/macos/.build" "$WT/landing/.next" "$WT/web/dist" "$WT/web/dist-panel"
FREE=$(df -h "$WT" | awk 'NR==2 {print $4}')
log "cleanup target/ macos/.build landing/.next web/dist web/dist-panel removed; ${FREE} free"
log "DONE $(ts)"
