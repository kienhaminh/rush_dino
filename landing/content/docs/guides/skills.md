---
title: "Skills"
description: "Reusable, on-demand procedures that bots search and load when a task calls for them."
---

**Skills** are modular Markdown playbooks that teach Dino and peer teammates how to handle specialized tasks — without bloating every prompt up front.

## How skills work

- **Live discovery:** In workspace chats, bots use the `skills` tool to search names, descriptions and server skill tags. The `search` action returns summaries. The `load` action reads the full instructions by name.
- **Pinned for the run:** Once a run starts with a skill, it keeps that exact loaded text for the entire run, even if the file is edited on disk while queued.
- **Per-bot scope:** Loading a skill in one bot's turn does not inject it into other bots' contexts — each teammate loads only what it needs.

## Bundled skills

Core skills cover bot management, skill creation and interactive chat cards. [Built-in Plugins](plugins.md) provide specialist workflows. For example, Video includes `video-script` for scripts and shot lists, `video` for source inspection and `video-editing` for cuts and export checks. Playback checks depend on the model and available media.

## Scheduled playbook metadata

Any skill can act as a scheduled playbook for [Routines](routines.md) by adding optional keys under `metadata` in its `SKILL.md` frontmatter:

```yaml
metadata:
  playbook: "true"
  default_schedule: "30 7 * * 1-5"
  needs: "calendar, gmail"
  read_only: "true"
  preferences: "send_time, skip_meetings"
```

- `playbook` (`"true"`) or `default_schedule` marks the skill as a schedulable playbook in the Desktop **Routines** picker and skill search results.
- `default_schedule` pre-fills a 5-field cron schedule when creating a new routine from the skill.
- `needs`, `read_only`, and `preferences` document prerequisites and per-routine settings keys stored separately in each routine's `playbookSettings`, so updating the skill (including via [Dreaming](dreaming.md)) upgrades every bound routine without overwriting personal settings.

## Customizing & safety

- **Your edits are preserved:** When RushDino updates bundled skills, any skill file you customized or added yourself is never overwritten.
- **Skills never grant permissions:** Selecting or loading a skill only provides instructions — it never unlocks new tools or bypasses [Safety & Guardrails](../ops/safety.md).
- **Skill updates** take effect when the next run loads the skill.
