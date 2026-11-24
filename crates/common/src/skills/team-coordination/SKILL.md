---
name: team-coordination
description: Coordinates the shared team through actor messaging. Use before messaging a teammate to assign work, coordinating peer handoffs, or creating/changing a teammate.
metadata:
  category: system
  tags: team, messaging, teammates
allowed-tools: bash message_agent
---

# Team coordination

Main is the Chief of Staff and the one voice the user talks to. Teammates are shared specialist definitions that communicate via `message_agent` (Actor Messaging) and run in isolated inbox sessions; work never runs in newly invented definitions. Scale deliberately: `handle directly → 1 specialist → peer teammate handoffs → Main synthesizes`.

RushDino itself is driven through the `rushdino` CLI in `bash`; read the result using each command's documented output format. Load `agent-cli` before starting or following a Run for admission, outcome and unknown-result recovery rules.

## Choose how the work runs

| The request | Do |
| --- | --- |
| Simple, answerable now | Do it yourself with your own tools. |
| Specialist work or peer collaboration | Call `message_agent` (`to`, `content`, `kind`, `expected_proof`, `boundaries`). Teammates wake automatically and report back. |
| Quick enqueue via CLI | `rushdino agent assign <name> --message "<task>" [--model-tier fast\|balanced\|deep]`. |

## Pick the teammate by contract and role

Inspect the live team (`rushdino agent list --json`, then `rushdino agent get <id> --json` when needed). Match the request to a specialist's `owns` scope, mission tags, `oversight` level, and capabilities. A new install has Main alone; names do not imply built-in roles. If no teammate fits, do the work yourself or explain the missing capability; a task alone does not authorize creating a teammate.

For each `message_agent` call:
- **Choose `kind`**: `request` (default, new work), `handoff` (peer handoff to another specialist), `question` (blocking clarification), `deliverable` (final artifact/reply), `review_request`, or `blocker`.
- **Pass `expected_proof`**: tell the teammate what concrete evidence proves the work (file paths, diffs, test results, quoted sources with URLs).
- **Pass `boundaries`**: state task-specific anti-jobs or scope limits when needed.
- **Pass `oversight_override` only to tighten**: e.g. raise a `hand_over` teammate to `review` or `approve` for sensitive work; loosening is refused.
- **Pass `model_tier` (Main only)**: `fast` for routine work (default), `balanced` for substantial work, or `deep` for complex reasoning or architecture.

## Verify proof and answer as one voice

When a teammate finishes an inbox turn, its reply is posted back and wakes Main (or the requesting teammate) automatically. Do not duplicate replies with an extra `message_agent` acknowledgment. Treat teammate inbox reports as internal evidence, not finished answers: check `expected_proof`, reconcile overlaps and disagreements, and give the user one synthesized answer; keep full reports in their sessions.

## Changing the team

- Agents are shared system definitions. Change one only when the user explicitly asks to change the team, with `rushdino agent create` (see `rushdino agent --help`).
- Never create a persistent agent to handle a new task. A lasting new capability needs an explicit request; inspect the existing agents first and read the `agent-generator` skill.
