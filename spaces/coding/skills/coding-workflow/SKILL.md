---
name: coding-workflow
description: Inspect coding Space repositories, work items, and runs, and coordinate peer bots cleanly.
allowed-tools: message_agent read bash
---

# Coding Space Workflow

## 1. Inspect Space state (read-only query tools)
- `coding_list_repos` — list tracked repositories.
- `coding_list_tasks` — list work items by `repo_id` or `status`.
- `coding_get_task` — fetch one work item and its recent `coding_runs`.
- `coding_list_runs` — inspect recent execution runs.

## 2. Collaborate with peer bots via `message_agent`
Inspect active bots with `rushdino agent list --json`, or create specialized coding bots (`rushdino agent create`) with explicit `rules`, `owns`, and `expected_proof` as needed.
Coordinate implementation, review, and verification cleanly via `message_agent` (`request`, `handoff`, `review_request`, `deliverable`, `blocker`).
