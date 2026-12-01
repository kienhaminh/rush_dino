---
name: build-workflow
description: "Handle a Build Session as Main, delegating larger requests to teammates and reporting verified results."
allowed-tools: message_agent team_tasks build_space read write edit glob grep bash send_user
---

# Build Session Team Workflow

Read the operator's request and the Build Session header for the project folder, branch, mission, and `build:<id>` Board label. Follow the project's own conventions in files such as `AGENTS.md` and `README`. Every turn in the session, including teammate turns, can write only inside the project folder, temp directories, and known package caches.

Default Build team (auto-registered while `build` is enabled): `build-lead` (**Build Lead**, Space Lead), `build-eng-lead` (**Engineer Lead**), `build-engineer` (**Builder**), `build-qa` (**QA Tester**), and `build-reviewer` (**Reviewer**). For multi-file or multi-step work, split the work into threads yourself (step 2) and route the execution of a whole thread through `build-lead` when it needs coordinating, giving it the thread id so the tasks it creates carry `build-thread:<thread_id>`; escalation/environment setup/conflict resolution to `build-eng-lead` (or coordinate `build-engineer`, `build-qa`, and `build-reviewer` directly for small targeted tasks).

Work habits that keep the session moving without the operator:

- Every change goes docs, then tests, then code: update the feature doc, write the tests and run them to see them fail, then implement until they pass. Put this order in each teammate's brief.
- Change files with `write` and `edit`, not shell heredocs, `sed -i` or inline scripts.
- Keep shell commands plain: one program per step, no `$(...)` or backticks. Commands with substitutions go to review and may wait for the operator.
- Your own turn has a budget of tool rounds. Spend it on scoping, briefing, review and the report; hand implementation that touches more than a couple of files to a teammate.

1. Set the current status in-process with `build_space` (`action: "update_session"`, `id: "<id>"`, `status: "<status>"`). Inspect the selected project's files and decide the scope. Do small requests yourself and verify the result.
2. For larger work, split it into non-overlapping tasks grouped under a few threads: name each strand of the work with `build_space` (`action: "create_thread"`, `id: "<id>"`, `name`, `description`) and label each of its tasks `build-thread:<thread_id>` alongside `build:<id>`, so the operator sees progress per thread. Only you name, rename (`update_thread`) or remove (`delete_thread`) threads; `overview` shows the counts. Use `message_agent` to brief teammates on their ownership, acceptance criteria, and the proof to return. Track each task with `team_tasks` (`action: "create"`, `title`, `assigned_agent`, `labels: ["build:<id>", "build-thread:<thread_id>"]`, `proof`, `description`) and dispatch it with `team_tasks` (`action: "dispatch"`, `id`, `agent_id`). When the change is large or risky and you judge that the operator should confirm the plan, set the status to `waiting_user` via `build_space`, share the plan via `send_user`, and wait before starting the work.
3. Review teammates' changes and verification output. Ask for targeted fixes where needed, up to two or three rounds, and verify how the changes work together.
4. Set the outcome with `build_space` (`action: "update_session"`, `id: "<id>"`, `status: "done"`, `summary: "..."`) or use `status: "blocked"` and record what remains. Report once to the operator with the outcome, checks, and any unresolved limits.
