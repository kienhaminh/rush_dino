---
title: "Skills"
description: "Reusable, on-demand procedures that bots search and load when a task calls for them."
---

**Skills** are modular Markdown playbooks that teach Dino and peer teammates how to handle specialized tasks — without bloating every prompt up front.

## How skills work

- **Live discovery:** During a run, a bot searches installed skills by name and description (`skill_search`) and loads only the ones relevant to the current task (`skill_load`).
- **Pinned for the run:** Once a run starts with a skill, it keeps that exact loaded text for the entire run, even if the file is edited on disk while queued.
- **Per-bot scope:** Loading a skill in one bot's turn does not inject it into other bots' contexts — each teammate loads only what it needs.

## Bundled skills

RushDino ships with built-in skills covering common workflows, including:

- **Visual & design work:** `visual-design`, `visual-research`, `art-direction`, `design-handoff`, `visual-critique`, `design-iteration`
- **Frontend engineering:** `frontend-design`, `emil-design-eng`, `modern-web-guidance`
- **Product & marketing:** `product-marketing`

## Customizing & safety

- **Your edits are preserved:** When RushDino updates bundled skills, any skill file you customized or added yourself is never overwritten.
- **Skills never grant permissions:** Selecting or loading a skill only provides instructions — it never unlocks new tools or bypasses [Safety & Guardrails](../ops/safety.md).
- **Versioned improvements:** [Dreaming](dreaming.md) can propose versioned updates to skills after passing automatic checks.
