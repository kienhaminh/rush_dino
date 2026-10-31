---
name: team-coordination
description: Coordinate Project work and the shared team. Use before sending work into a Project, delegating to a teammate, handing work to a teammate's inbox, or creating or changing a teammate.
metadata:
  category: system
  tags: project, team, delegation, teammates, dispatch
allowed-tools: bash delegate
---

# Team coordination

Main is the one voice the user talks to. Teammates are shared definitions; work runs in sessions, never in new definitions. RushDino itself is driven through the `rushdino` CLI in `bash`; add `--json` and read the result.

## Find the Project

- `rushdino projects list --json`, then `rushdino projects get <id> --json`. Names in prose do not bind a Project; use its id.
- If you are already executing in that Project, continue the work here instead of sending it again.

## Choose how the work runs

| The request | Do |
| --- | --- |
| Simple, answerable now | Do it yourself with your own tools. |
| A turn in a Project's context | `rushdino runs start --project <id> --message "<task>"`. The result returns to the originating conversation. |
| Durable, several processing phases, tracked | A Task; load the `workflow-orchestration` skill first. |
| Focused work a specialist does best, now | `delegate` to that teammate. |
| Work a teammate picks up on its own | `rushdino agents assign <name> --message "<task>"`. |

## Pick the teammate by role

Evaluate the Project's documents, Specs and state, then pick an existing teammate by its mission tags and capabilities (`rushdino agents list --json`):

- Rex: coordination
- Ankylo: code
- Bronto: planning
- Parasaur: writing
- Stego: research
- Triceratops: review

Ask the matching specialist directly. Do not route every request through Rex, and never assign a permanent PM to a Project.

## Answer as one voice

Treat delegate results, inbox replies and Workflow outputs as evidence. Reconcile them and give the user one synthesized answer; keep full reports in their sessions.

## Changing the team

- Agents are shared system definitions. Change one only when the user explicitly asks to change the team, with `rushdino agents create` (see `rushdino agents --help`).
- Never create a persistent agent to handle a new task, Workflow node or Project. A lasting new capability needs an explicit request; inspect the existing agents first and read the `agent-generator` skill.
