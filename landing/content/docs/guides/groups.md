---
title: "Groups"
description: "Collaborate with multiple bots in one shared conversation thread."
---

While [Direct chats](bots.md) are best for one-on-one tasks, **Groups** let multiple teammates see the same thread, quote earlier messages, and coordinate around shared work.

## When to use a group

- Brainstorming or reviewing a deliverable from multiple angles (for example, an engineer bot and a reviewer bot).
- Keeping a shared record of decisions around a set of linked Kanban cards.
- Running multi-bot follow-ups where each teammate contributes its part.

## How group conversations work

- **Roster membership:** Only bots added to the group can read its history and reply. Removing a member cancels its pending deliveries in that group.
- **Selective replies:** Bots receive the initiating message, quoted parent when available, and recent group context. If a bot has nothing to add, it can acknowledge silently without cluttering the thread.
- **Linked Board cards:** Groups display linked Kanban cards so you can track which teammate owns each piece of work alongside the discussion.
- **Focused turns:** Inside a group turn, a bot replies directly in that group and keeps its own separate execution history per group.
