---
title: "Dreaming"
description: "How the background Dreamer reviews recent runs, consolidates Memory, and proposes skill improvements."
---

**Dreaming** is RushDino's background learning loop. Instead of slowing down your active chats with memory bookkeeping, a single background Dreamer runs periodically while your server is idle or overnight.

## What Dreaming does

1. **Reviews recent runs:** Reads completed conversations, Space work, and internal teammate turns since the last dream.
2. **Updates derived Memory & Guidance:** Extracts durable preferences, recurring patterns, and task diagnostics into the appropriate [Memory](memory.md) scope (General, per-Space, or per-bot). For active outside channels, Dreaming also reviews new conversation text (excluding tool outputs, images, and attachments) to keep shared channel memory and headlines current while leaving operator/staff instructions intact.
3. **Consolidates & prunes:** Tidies older notes so prompts stay focused and fast.
4. **Proposes skill updates & playbooks:** When Dreaming spots a repeatable procedure or a better way to handle a task, it can propose a versioned update to an installed [Skill](skills.md) (preserving any playbook frontmatter such as `default_schedule`, `needs`, `preferences`, and `read_only`). Mature static recurring routines (3+ completed runs without a bound skill) also receive passive playbook proposals with `SKILL.md` frontmatter in **Brain → Skills** — never auto-applied.
5. **Flags near collisions for review:** When a new derived record matches an existing record's subject and attribute but differs in wording or polarity, Dreaming logs a near collision you can resolve in **Brain → Memory**.

## Key guarantees

- **Never blocks foreground chat:** Foreground turns never write derived memory directly; Dreaming owns all derived records.
- **One dream at a time:** Runs on a periodic schedule, skips if there is no new activity, and resumes cleanly without duplicate effects if interrupted.
- **Bot prompts stay intact:** Dreaming updates Memory, Guidance, and validated Skills — it does not silently rewrite your bots' core instructions.
