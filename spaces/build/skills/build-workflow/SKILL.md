---
name: build-workflow
description: "Orchestrate a Project-scoped Build Session across Dino and assigned peer bots: supports both Main coordinator delegation and direct parallel assigned-bot auto-read."
allowed-tools: message_agent read glob grep bash send_user
---

# Build Session Team Workflow

You are working inside a **Project-scoped Build Session** (`/spaces/build`). Projects define repository path, architecture/workflow instructions, and assigned peer bots (`agent_id`, `role_label`, `responsibilities`, `file_scope`).

Every session turn is tagged with `[Build Session: <id> | Project: <name> | Repo: <path> | Branch: <branch> | Mode: <mode> | Dispatch: <main_coordinator|assigned_bots> | Mission: <mission_id> | Board label: build:<id>]`.

## 1. Track state with CLI & read-only tools
- Inspect Build Space state via read-only tools: `build_list_repos`, `build_list_project_assignments`, `build_list_sessions`, `build_get_session`, `build_list_runs`.
- Keep the Build Session status updated via CLI:
  `rushdino build update <session_id> --status <analyzing|planning|building|reviewing|waiting_user|done|blocked> [--summary "..."]`
- Manage session sub-tasks on the shared Kanban Board tagged `build:<session_id>` via `rushdino task`:
  `rushdino task create --title "..." --agent <bot_id> --labels build:<session_id> --proof "..." --description "Files: ... | Acceptance: ..."`
  `rushdino task dispatch <task_id>`

## 2. Two Dispatch Modes

### Mode A — `main_coordinator` (Main reads & delegates)
1. Read the Project instructions and assigned bot roster included in the Build Session prompt (and inspect `rushdino agent list --json` if needed).
2. **Small scope** (1–2 files, single concern): inspect/implement directly, verify, and report concisely.
3. **Multi-part or cross-layer work**:
   - Split work across the project's assigned bots (preferring their configured `role_label`, `responsibilities`, and `file_scope`) using `message_agent` and `rushdino task create --labels build:<id>`.
   - Respect **Mode**:
     - If `confirm_plan`: update session status to `waiting_user`, send the breakdown & file boundaries via `send_user`, and wait for operator confirmation before code edits.
     - If `auto_run`: move status to `building` and dispatch non-overlapping tasks immediately.

### Mode B — `assigned_bots` (Assigned bots auto-read & Main synthesizes)
1. Each `auto_read` bot assigned to the Project receives the operator request directly in its inbox along with the Project instructions, its `role_label`, `responsibilities`, `file_scope` boundary, and a linked `build:<session_id>` Board task.
2. **As an assigned peer bot**: stay strictly within your `file_scope` (unless performing read-only inspection), run targeted verification checks, and reply directly to `main` with modified file paths and observed test/command outputs.
3. **As Main when teammates report back**: review every teammate's verified proof, cross-check `git diff` / tests if needed, send targeted follow-up fixes if defects remain (**max 2–3 rounds**), mark the session `done` (`rushdino build update <id> --status done --summary "..."`), and deliver one clean synthesized response to the operator.
