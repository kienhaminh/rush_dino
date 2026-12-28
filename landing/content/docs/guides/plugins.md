---
title: "Plugins"
---

# Plugins

Plugins bundle optional skills (and, in upcoming releases, connectors and bot templates) so you can keep your core workspace lean and install extra capabilities only when you need them.

Open **Plugins** from the left sidebar (`⌘6`). The grid shows installed plugins first. Click a card to see its included skills.

## Built-in skills vs. plugins

RushDino ships a small set of core built-in skills that stay available automatically:

- `manage-bots` — create, update, and organize teammates with consistent names and position tags.
- `skill-creator` — author, structure, and test reusable `SKILL.md` playbooks.
- `verify-work` — prove deliverables are right before reporting completion.
- `video` — inspect, listen to, cut, render, and verify video in My Space or attachments.
- `interactive-ui` — build native interactive cards, charts, tables, and diagrams in chat.

General-purpose domain skills live in optional official plugins you can install with one click:

- **Software Factory** (`software-factory`) — `cli-delegation` and `git-worktrees`.
- **Design Studio** (`design-studio`) — consolidated `visual-design`, `frontend-design`, and `emil-design-eng`.
- **Web Platform** (`web-platform`) — `modern-web-guidance`.
- **Product Marketing** (`product-marketing`) — `product-marketing`.

## Manage plugins

- **Install:** pick a plugin from the catalog and click **Install**, or run `rushdino plugins install <id-or-path>`.
- **Enable / Disable:** toggle an installed plugin on or off without removing its files (`rushdino plugins enable|disable <id>`).
- **Remove:** open a plugin's details panel and choose **Remove Plugin…** (`rushdino plugins remove <id>`).
