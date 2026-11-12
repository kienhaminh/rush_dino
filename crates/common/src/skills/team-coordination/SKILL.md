---
name: team-coordination
description: Coordinate Project work and the shared team. Use before sending work into a Project, delegating to a teammate, handing work to a teammate's inbox, or creating or changing a teammate.
metadata:
  category: system
  tags: project, team, delegation, teammates, dispatch
allowed-tools: bash delegate
---

# Team coordination

Main is the one voice the user talks to. Teammates are shared definitions; work runs in sessions, never in new definitions. RushDino itself is driven through the `rushdino` CLI in `bash`; read the result using each command's documented output format. Load `agent-cli` before starting or following a Run for admission, outcome and unknown-result recovery rules.

## Find the Project

- `rushdino project list --json`, then `rushdino project get <id> --json`. Names in prose do not bind a Project; use its id.
- If you are already executing in that Project, continue the work here instead of sending it again.

## Choose how the work runs

| The request | Do |
| --- | --- |
| Simple, answerable now | Do it yourself with your own tools. |
| A turn in a Project's context | Discover `run.start` with `rushdino catalog describe --command-id run.start --json`, then admit it with `--project-id <id> --message "<task>" --request-id <request-id>` (no `--json`). Keep that identity and payload for reconciliation; admission is not work completion. The result returns to the originating conversation. |
| Durable, tracked work using a Workflow | A Task; load the `workflow-orchestration` skill first. |
| Focused work a specialist does best, now | `delegate` to that teammate. |
| Work a teammate picks up on its own | `rushdino agent assign <name> --message "<task>" [--model-tier fast\|balanced\|deep]`. |

## Pick the teammate by role

Evaluate the Project's documents, Specs and state, then pick an existing teammate by its mission tags and capabilities (`rushdino agent list --json`):

- Rex: coordination
- Ankylo: code
- Bronto: planning
- Parasaur: writing
- Stego: research
- Triceratops: review

Ask the matching specialist directly. Do not route every request through Rex, and never assign a permanent PM to a Project.

For each `delegate` call or `agent assign`, Main chooses the tier for the task: `fast` for routine work (the default), `balanced` for substantial work, and `deep` for unusually difficult reasoning or complex work. Pass it as `model_tier` to `delegate` or `--model-tier` to `agent assign`. The active provider resolves the tier to a model. Choose the tier independently for each task without asking the user to select a model.

## Answer as one voice

Treat delegate results, inbox replies and Workflow outputs as evidence. Reconcile them and give the user one synthesized answer; keep full reports in their sessions.

## Changing the team

- Agents are shared system definitions. Change one only when the user explicitly asks to change the team, with `rushdino agent create` (see `rushdino agent --help`).
- Never create a persistent agent to handle a new task, Workflow node or Project. A lasting new capability needs an explicit request; inspect the existing agents first and read the `agent-generator` skill.
