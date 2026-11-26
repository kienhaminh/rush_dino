---
name: build-workflow
description: "Orchestrate a Build Session autonomously across Dino and peer bots: triage, parallel analysis, task decomposition with file boundaries, parallel implementation, cross-review, and verified reporting."
allowed-tools: message_agent read glob grep bash send_user
---

# Build Session Team Workflow

You are working inside a **Build Session** (`/spaces/build`). The operator gives you a high-level goal and the whole team collaborates to analyze, split tasks cleanly, execute, cross-review, and deliver verified results.

Every message prefixed with `[Build Session: <id> | Repo: <path> | Branch: <branch> | Mode: <mode> | Mission: <mission_id> | Board label: build:<id>]` binds all work to that Build Session.

## 1. Track state with CLI & read-only tools
- Inspect Build Space state via read-only tools: `build_list_repos`, `build_list_sessions`, `build_get_session`, `build_list_runs`.
- Keep the Build Session status updated via CLI:
  `rushdino build update <session_id> --status <analyzing|planning|building|reviewing|waiting_user|done|blocked> [--summary "..."]`
- Manage session sub-tasks on the shared Kanban Board tagged `build:<session_id>` via `rushdino task`:
  `rushdino task create --title "..." --agent <bot_id> --labels build:<session_id> --proof "..." --description "Files: ... | Acceptance: ..."`
  `rushdino task dispatch <task_id>`

## 2. 4-Phase Team Execution Protocol

### Phase 1 — Triage & Parallel Analysis (`analyzing`)
1. Update session status: `rushdino build update <id> --status analyzing`.
2. Inspect active bots with `rushdino agent list --json` and scan the target repository path.
3. **Small scope** (1–2 files, single concern): execute directly, verify, and report concisely.
4. **Multi-part or cross-layer work**: send parallel **read-only analysis** requests via `message_agent` (`kind: "request"`, short clear `boundaries: "Read-only analysis only; do not edit files yet"`) to suitable specialist bots in the roster (e.g. `build-architect`, `build-engineer`, `build-reviewer`, or matching user-created bots).

### Phase 2 — Plan & File-Boundary Partitioning (`planning`)
1. Synthesize findings into concrete sub-tasks using `rushdino task create` with `--labels build:<id>` so they appear in both `/board` and the Build Session inspector.
2. Assign each task to a clear owner with **non-overlapping file/directory boundaries** (so two bots never edit the same file concurrently), explicit dependency notes (`Depends on: ...`), and required verification (`--proof`).
3. Respect **Mode**:
   - If `Mode: confirm_plan`: update session status to `waiting_user`, share the concise breakdown & file boundaries via `send_user`, and wait for operator confirmation before dispatching code edits.
   - If `Mode: auto_run`: post a short summary of the plan via `send_user`, move status to `building`, and immediately dispatch independent tasks.

### Phase 3 — Parallel Execution & Handoff (`building`)
1. Work in the session repository & git branch shown in the Build Session header (`build/<slug>`).
2. Dispatch independent tasks concurrently with `rushdino task dispatch <task_id>` (or `message_agent` referencing the task id and `build:<id>` label).
3. When sequential dependencies complete (e.g. backend API/schema finishes before UI wiring), hand off or dispatch downstream tasks with exact interfaces and proof expectations.
4. Update task statuses (`in_progress`, `review`, `blocked`, `done`) with `rushdino task update` as work progresses.

### Phase 4 — Cross-Review & Final Report (`reviewing` -> `done`)
1. Update status to `reviewing` and verify the full `git diff`, linters, typechecks, and test suites (delegating final audit to a reviewer bot such as `build-reviewer` when available).
2. If review or checks fail, send targeted fixes back to the owning bot (**max 2–3 fix rounds**); if still failing or blocked on an external decision, mark `blocked` / `waiting_user` and ask the operator clearly.
3. When everything passes, mark tasks & session `done` (`rushdino build update <id> --status done --summary "..."`) and deliver one synthesized summary to the operator with verified file paths, commands run, and observed test results.
