---
name: team-coordination
description: Coordinates peer bots through actor messaging, shared Kanban tasks, and self-declared rules. Use before messaging another bot or coordinating on the team board.
metadata:
  category: system
  tags: bots, messaging, rules, coordination
allowed-tools: message_agent team_tasks
---

# Peer bot coordination

Dino (`main`) is the Primary Bot, and all bots in the workspace database operate as peers. Bots communicate via `message_agent` (Actor Messaging) and coordinate work on the shared Kanban board via `team_tasks` directly in-process — never call `rushdino` over HTTP or `bash`.

## Choose how the work runs

| The request | Do |
| --- | --- |
| Simple, answerable now | Do it yourself with your own tools. |
| Specialist or multi-bot work | Call `message_agent` (`to`, `content`, `kind`, `expected_proof`, `boundaries`). Bots wake automatically and reply back. |
| Track or dispatch board tasks | Call `team_tasks` (`list`, `get`, `create`, `update`, `delete`, `dispatch`). |

## Pick a bot by rules and contract

If the target bot is already listed in `## Peer Bots` or named by the user, call `message_agent` directly. If you need to inspect active bots or inspect a bot's `rules` and capabilities, call `team_tasks` with `action: "list_agents"` or `action: "get_agent"`. A fresh database starts with Dino alone.

For each `message_agent` call:
- **Choose `kind`**: `request` (default, new work), `handoff` (peer handoff to another bot), `question` (blocking clarification), `deliverable` (final artifact/reply), `review_request`, or `blocker`.
- **Pass `expected_proof`**: tell the recipient what concrete evidence proves the work (file paths, diffs, test results, quoted sources with URLs).
- **Pass `boundaries`**: state task-specific rules, disallowed actions, or scope limits when dividing responsibilities between bots.
- **Do not pick a model**: each bot runs on the model and tier set in its own settings.

## Verify proof and answer as one voice

When a bot finishes an inbox turn, its reply is posted back and wakes the requester (or Dino on the originating chat) automatically. Do not duplicate replies with an extra `message_agent` acknowledgment. Check `expected_proof`, reconcile overlaps and disagreements, and give the user one synthesized answer.

## Board tasks, bot definitions, and operator-only administration

- **Shared Board (`/board`)**: Dino and peer bots track and coordinate multi-step work on the shared Kanban board via `team_tasks` (`list`, `get`, `create`, `update`, `dispatch`, `delete`). Keep card statuses (`backlog`, `in_progress`, `review`, `blocked`, `done`) current so peers and the operator have one source of truth.
- **Creating or updating bots (Main in operator chat)**: In direct operator conversations (`Turn::Main`, excluding external channels and read-only background turns), Dino (`main`) can create new peer bots or update/rename existing bots (`display_name`, `description`, `system_prompt`, `rules`, `skills`, `tools`, `icon`, `color`, `avatar`, `claim_tags`, `inbox_enabled`, `model_tier`, `profile_id`, `model`, `effort`) in-process via `team_tasks` (`create_agent`, `update_agent`), while preserving Space ownership.
- **Operator-only actions**: Deleting bots, installing/removing skills, editing host config or credentials, and running `rushdino` admin CLI commands are strictly **operator-only** in the RushDino app or terminal. Ask the operator when a bot needs to be deleted, a skill installed/removed, or host settings/credentials changed.
