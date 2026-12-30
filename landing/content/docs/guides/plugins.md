---
title: "Plugins"
---

# Plugins

Open **Plugins** from the sidebar to see which capabilities your workspace provides. Select a plugin to inspect its skills, tools and views. All bots share the workspace selection. Device availability, account connections, task scope and your security settings still apply.

## Built-in Plugins

You can switch off the Space browser and still work with linked files through Documents, Design Studio, Music and Video. Open a file from its link in Chat or Board. The editor for that format must be enabled. Device-backed operations still need a connected desktop with permission to use the file.

RushDino ships these plugins with the app. The first ten are enabled by default unless you have saved a different choice.

| Plugin | What it provides |
| --- | --- |
| Board | Kanban and task details. You can still respond to questions and review submissions in Chat when Board is hidden. |
| Space | Browse linked files, organize artifacts and work on local pages. |
| Video | Script writing, footage inspection, editing and rendering. Project operations need a linked device and accessible footage. |
| Design Studio | Design guidance, canvas editing and image generation with a configured provider. |
| Documents | Office documents, spreadsheets and presentations. |
| Software Factory | Implementation, debugging, testing, code review and Git workflows. |
| Browser | Browser control when the server permits it. |
| Music | Song authoring and editing. |
| Telegram | Pair bots and exchange messages through configured Telegram accounts. |
| Web Platform | Optional web development guidance. |
| Product Marketing | Optional marketing workflows. |

To change the selection from the CLI, run `rushdino plugins list`, then use `rushdino plugins disable video` or `rushdino plugins enable video`. Install an optional pack first with `rushdino plugins install web-platform`.

Disabling a plugin hides its skills from new searches and prevents new calls to its tools. A running conversation may still contain instructions already loaded. Work already handed to a device can finish. Disabling a plugin keeps saved files and task records. If a task needs a specific disabled destination, re-enable it before retrying delivery.

## External Plugins

Install a trusted local folder containing `plugin.json` and its declared skills with `rushdino plugins install /path/to/plugin`. The folder must be accessible to the server. Local skill packages cannot register native tools or views. Remove an external package with `rushdino plugins remove <id>`. Keep your original project folder for future updates.

## Built-in skills vs. plugins

Bot management, skill creation and interactive chat cards are [core skills](skills.md). Bots can search for enabled plugin skills as needed. A plugin may also provide a view without adding a tool or a skill.
