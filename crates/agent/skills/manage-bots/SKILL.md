---
name: manage-bots
description: Create, update, grant permissions to, or delete peer bots using the `team` tool, and coordinate parallel work through the shared `task` queue. Use when the operator asks for a new specialist bot, permission delegation, or lasting profile changes.
metadata:
  category: team
  tags: team, bot, peer, roster, permission, create bot, update bot, delete bot, grant, tạo bot, sửa bot, xóa bot, phân quyền
---

# Manage bots

All bots in RushDino are equal-standing peers identified by `id` (`main` is the default seeded bot and cannot be deleted). Every peer manages its own conversation and collaborates through the shared `task` queue and shared `memory`.

## Inspect before writing

1. Always call `team(action: "list")` first to check existing bot IDs, names, instructions, and granted permissions before creating or updating a bot.
2. Check your own permissions in that roster—never attempt actions you are not granted, and explain clearly to the operator if a permission is missing.

## Permissions (`<resource>:<action>`)

- Bot management: `bots:create`, `bots:update`, `bots:delete`, `bots:grant`
- Task coordination: `tasks:create`, `tasks:assign`, `tasks:cancel`
- **No privilege escalation:** with `bots:grant`, you can only delegate permissions that you already hold yourself.

## Creating and updating peers (`team`)

- **Create (`team(action: "create", ...)`):**
  - Provide a concise `name`, optional lowercase kebab-case `id`, focused `instructions` (standing duties, standards, and scope—no temporary task state), optional `model` / `effort`, and only the `permissions` the role actually needs.
  - Keep instructions concise and actionable under short `##` headings; omit generic rules that already live in the shared system prompt.
- **Update (`team(action: "update", id: ..., ...)`):**
  - Send only the fields that need to change (`name`, `instructions`, `model`, `effort`, or `permissions`).
  - Updating `permissions` requires `bots:grant` and replaces the bot's permission list with the new validated set.
- **Delete (`team(action: "delete", id: ...)`):**
  - Confirm intent if destructive; `main` cannot be deleted.

## Coordinating work (`task`)

- Keep one-off assignments, deliverables, and progress in `task(action: "create", ...)`, never inside a bot's permanent `instructions`.
- Write self-contained `scope` and `acceptance_criteria`, use `depends_on` for ordering, and set `resources` (paths/keys) when parallel peers could conflict on the same files.
- Leave `assigned_to` unset so idle peers self-pick matching tasks, or set `assigned_to` when a specific peer should own it.

## Verify

After `create`, `update`, or `delete`, verify the final roster with `team(action: "list")` and report the saved `id`, `name`, and granted `permissions` concisely to the operator.
