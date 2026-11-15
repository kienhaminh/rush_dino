---
name: team-coordination
description: Coordinates the shared team. Use before delegating to a teammate, handing work to a teammate's inbox, or creating or changing a teammate.
metadata:
  category: system
  tags: team, delegation, teammates
allowed-tools: bash delegate
---

# Team coordination

Main is the one voice the user talks to. Teammates are shared definitions; work runs in sessions, never in new definitions. RushDino itself is driven through the `rushdino` CLI in `bash`; read the result using each command's documented output format. Load `agent-cli` before starting or following a Run for admission, outcome and unknown-result recovery rules.

## Choose how the work runs

| The request | Do |
| --- | --- |
| Simple, answerable now | Do it yourself with your own tools. |
| Focused work a specialist does best, now | `delegate` to that teammate. |
| Work a teammate picks up on its own | `rushdino agent assign <name> --message "<task>" [--model-tier fast\|balanced\|deep]`. |

## Pick the teammate by role

Pick an installed teammate by its current mission tags and capabilities (`rushdino agent list --json`, then `rushdino agent get <id> --json` when needed). A new install has Main alone; names do not imply built-in roles. Ask the matching specialist directly. If none fits, do the work yourself or explain the missing capability; a task alone does not authorize creating a teammate.

For each `delegate` call or `agent assign`, Main chooses the tier for the task: `fast` for routine work (the default), `balanced` for substantial work, and `deep` for unusually difficult reasoning or complex work. Pass it as `model_tier` to `delegate` or `--model-tier` to `agent assign`. The active provider resolves the tier to a model. Choose the tier independently for each task without asking the user to select a model.

## Answer as one voice

Treat delegate results and inbox replies as evidence. Reconcile them and give the user one synthesized answer; keep full reports in their sessions.

## Changing the team

- Agents are shared system definitions. Change one only when the user explicitly asks to change the team, with `rushdino agent create` (see `rushdino agent --help`).
- Never create a persistent agent to handle a new task. A lasting new capability needs an explicit request; inspect the existing agents first and read the `agent-generator` skill.
