---
title: "Memory & Knowledge"
description: "How RushDino scopes memories across your workspace, per Space, and per bot, alongside the Knowledge base."
---

RushDino keeps one local memory store on your server so your team remembers context without you repeating the same instructions.

## Three memory scopes

1. **General memory** — operator preferences, formatting habits, and facts that apply across everything you do.
2. **Per-Space memory** — project-specific decisions, file conventions, and context scoped to one [Space](spaces.md).
3. **Per-bot memory** — lessons and operating notes belonging to a specific teammate.

## Pinned instructions & Knowledge base

- **Pinned instructions:** Durable preferences or rules you want bots to follow consistently stay pinned across turns.
- **Knowledge base:** Longer reference notes and facts stored in the Knowledge base can be looked up on demand when a bot needs them for a task.

## How memory is updated

Foreground chat tools never overwrite derived memory directly. Instead, a single background [Dreaming](dreaming.md) process reviews recent activity and maintains derived memory and guidance safely between runs.

You can inspect, edit, or clear memory entries directly from the RushDino Desktop app.
