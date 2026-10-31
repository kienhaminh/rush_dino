---
name: team-coordination
description: Coordinate Project work and the shared team. Use before dispatching work into a Project, delegating to a teammate, asking a teammate through the inbox, or creating, changing or deleting a teammate.
metadata:
  category: system
  tags: project, team, delegation, teammates, dispatch
allowed-tools: project delegate agent_inbox agent_team spawn_agents task workflow
---

# Team coordination

Main is the one voice the user talks to. Teammates are shared definitions; work runs in sessions, never in new definitions.

## Find the Project

- Discover it with `project` action `search` (with a query) or `list`. A `rushdino://projects/<projectId>` reference identifies it. Names in prose do not bind a Project.
- If you are already executing in that Project, continue the work here instead of dispatching it again.

## Choose how the work runs

| The request | Use |
| --- | --- |
| Simple, answerable now | Do it yourself. |
| A direct turn in a Project's context | `project` action `dispatch` with `project_id` and `task`. Results return to the originating conversation. |
| Durable, several processing phases, tracked | `task` with `projectId`; load the `workflow-orchestration` skill first. |
| The user asks to create or run a Workflow | `workflow`, not a Task or a dispatch. |
| Focused work a specialist does best | `delegate` to that teammate. |

## Pick the teammate by role

Evaluate the Project's documents, Specs and state, then pick an existing teammate by its mission tags and capabilities:

- Rex: coordination
- Ankylo: code
- Bronto: planning
- Parasaur: writing
- Stego: research
- Triceratops: review

Ask the matching specialist directly. Do not route every request through Rex, and never assign a permanent PM to a Project. When capabilities or health are uncertain, inspect `agent_team` list/get first.

## Answer as one voice

Treat delegate results, inbox replies and Workflow outputs as evidence. Reconcile them and give the user one synthesized answer; keep full reports in their sessions.

## Changing the team

- Agents are shared system definitions. Teammates may only list/get them.
- Main updates, resumes, creates or deletes a definition only when the user explicitly asks to change the team.
- Never create a persistent agent to handle a new task, Workflow node or Project. Only an explicit request for a lasting team capability authorizes `spawn_agents`; inspect the existing agents first and read the `agent-generator` skill.
- `agent_inbox` uses the executing agent's identity automatically; omit `from`.
