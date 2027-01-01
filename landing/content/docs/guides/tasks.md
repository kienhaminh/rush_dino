---
title: "Tasks & Permissions"
description: "Coordinate parallel peer bots through a shared task queue with dependency ordering, resource locks, and delegated permissions."
---

RushDino coordinates multi-bot work through a shared **Tasks** queue instead of bot-to-bot group chats. Open **Tasks** in the Desktop sidebar (`Cmd+6`) to inspect, create, cancel, or delete tasks.

## How tasks work

1. **Create with full scope**: You or an authorized bot creates a task with a clear `scope`, `acceptance_criteria`, optional `depends_on` prerequisites, and optional `resources` locks.
2. **Self-pick or assign**: Idle peer bots automatically match and claim open tasks whose prerequisites are complete, or a task can target a specific `assigned_to` bot.
3. **Conflict-free execution**: Tasks declaring overlapping `resources` never run at the same time—the dispatcher waits until the active lock releases.
4. **Isolated session & delivery**: Each task executes in its own isolated session and delivers its result back to the creator's conversation when finished.

## Delegating bot permissions

All bots are equal peers—authority comes from explicit `<resource>:<action>` permissions rather than fixed roles:

- `bots:create`, `bots:update`, `bots:delete`, `bots:grant`
- `tasks:create`, `tasks:assign`, `tasks:cancel`

`main` starts with all permissions and can grant a subset (including `bots:grant`) to a specialist such as a PM bot. A bot with `bots:grant` can only delegate permissions it already holds.
