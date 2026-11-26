---
name: team-coordination
description: Coordinates peer bots through actor messaging and self-declared rules. Use before messaging another bot, delegating peer work, or creating/updating bots and rules.
metadata:
  category: system
  tags: bots, messaging, rules, coordination
allowed-tools: bash message_agent
---

# Peer bot coordination

Dino (`main`) is the Primary Bot, and all bots in the workspace database operate as peers. Bots communicate via `message_agent` (Actor Messaging) and execute in isolated inbox sessions with their own self-declared `rules`, `owns` scope, and oversight level.

RushDino itself is driven through the `rushdino` CLI in `bash`; read the result using each command's documented output format. Load `agent-cli` before starting or following a Run.

## Choose how the work runs

| The request | Do |
| --- | --- |
| Simple, answerable now | Do it yourself with your own tools. |
| Specialist or multi-bot work | Call `message_agent` (`to`, `content`, `kind`, `expected_proof`, `boundaries`). Bots wake automatically and reply back. |
| Quick enqueue via CLI | `rushdino agent assign <id> --message "<task>" [--model-tier fast\|balanced\|deep]`. |

## Pick a bot by rules and contract

If the target bot is already listed in `## Peer Bots` or named by the user, call `message_agent` directly — do not run `bash` first. Only if you need to check newly created bots not yet in `## Peer Bots`, run `rushdino agent list --json` as a single plain command (never pipe it into `python3`/`node` or chain extra shell commands with `;`, which triggers shell approval). Call `rushdino agent get <id> --json` only when you specifically need a bot's full contract. Match the request to a bot's `owns` scope, self-declared `rules`, `oversight` level, and capabilities. A fresh database starts with Dino alone.

For each `message_agent` call:
- **Choose `kind`**: `request` (default, new work), `handoff` (peer handoff to another bot), `question` (blocking clarification), `deliverable` (final artifact/reply), `review_request`, or `blocker`.
- **Pass `expected_proof`**: tell the recipient what concrete evidence proves the work (file paths, diffs, test results, quoted sources with URLs).
- **Pass `boundaries`**: state task-specific rules, anti-jobs, or scope limits when dividing responsibilities between bots.
- **Pass `oversight_override` only to tighten**: e.g. raise a `hand_over` bot to `review` or `approve` for sensitive work; loosening is refused.
- **Pass `model_tier` (optional)**: `fast` (default), `balanced`, or `deep`.

## Verify proof and answer as one voice

When a bot finishes an inbox turn, its reply is posted back and wakes the requester (or Dino on the originating chat) automatically. Do not duplicate replies with an extra `message_agent` acknowledgment. Check `expected_proof`, reconcile overlaps and disagreements, and give the user one synthesized answer.

## Creating or updating bots, rules & board tasks

- **Shared Board (`/board`)**: Dino and peer bots track and coordinate multi-step work on the shared Kanban board via `rushdino task` (`list`, `create`, `update`, `dispatch`, `delete`; see `rushdino task --help`). Keep card statuses (`backlog`, `in_progress`, `review`, `blocked`, `done`) current so peers and the operator have one source of truth.
- Bots are stored in the SQLite `bots` table. Any active bot may create or update peer bots and their rules with `rushdino agent create` (see `rushdino agent --help` and the `agent-generator` skill).
- Deleting a bot (`rushdino agent delete <id>`), host Security level, and credentials remain restricted.
