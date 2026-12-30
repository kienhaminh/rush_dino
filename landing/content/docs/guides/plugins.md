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
| Computer Use | Control of a permitted connected desktop. |
| Music | Song authoring and editing. |
| Telegram | Pair bots and exchange messages through configured Telegram accounts. |
| Web Platform | Optional web development guidance. |
| Product Marketing | Optional marketing workflows. |

To change the selection from the CLI, run `rushdino plugins list`, then use `rushdino plugins disable video` or `rushdino plugins enable video`. Install an optional pack first with `rushdino plugins install web-platform`.

Disabling a plugin hides its skills from new searches and prevents new calls to its tools. A running conversation may still contain instructions already loaded. Work already handed to a device can finish. Disabling a plugin keeps saved files and task records. If a task needs a specific disabled destination, re-enable it before retrying delivery.

## Realtime Computer Use on macOS

On macOS 14 or later, sign in to Codex with ChatGPT on the connected Mac. Desktop needs Accessibility and Screen Recording. Ask for realtime control and explicitly name the background window you want to share with ChatGPT. For example, “Share my Calculator window with ChatGPT in realtime and press 1, 2, then 3 in the background.”

This experimental mode streams video of that window only. It uses a silent audio track and never opens the microphone. You can specify two to eight button names in order, or give a navigation goal and let the model choose up to eight button presses. For example, “Share the demo calendar window with ChatGPT in realtime and show February 2027.” RushDino reviews a fixed sequence once. For a goal, it reviews streaming first, then checks each proposed button against a fresh screenshot and the current window. The model decides when to stop. Check the final view before relying on the result. Use separate actions for typing, dialogs and external effects. Avoid windows containing private information.

You can switch between other apps while the bot works. Keep the target app in the background. Bringing it to the front interrupts control. If the image changes before streaming and the window and controls still match, Desktop can submit one fresh screenshot for review. Small, uniform brightness shifts across the window can be ignored during realtime navigation. If the controls change during review, Desktop stops. If video stalls, Desktop can restart capture once after checking that the same window is still current. It never automatically repeats a click.

Press Escape to stop. Check the window before retrying a partial sequence. A session lasts at most 50 seconds. Availability depends on ChatGPT's experimental Skydive protocol and your account. If unavailable, use regular background control.

### Realtime review

Desktop uses the connected Mac’s ChatGPT sign-in to review the window image, the request and proposed actions. It stops if review is unavailable, if permission is withdrawn, or if approval is unclear. Realtime review does not require a TypeSafe account. The bot’s configured model can still receive screenshots during regular computer control.

## External Plugins

Install a trusted local folder containing `plugin.json` and its declared skills with `rushdino plugins install /path/to/plugin`. The folder must be accessible to the server. Local skill packages cannot register native tools or views. Remove an external package with `rushdino plugins remove <id>`. Keep your original project folder for future updates.

## Built-in skills vs. plugins

Bot management, skill creation and interactive chat cards are [core skills](skills.md). Bots can search for enabled plugin skills as needed. A plugin may also provide a view without adding a tool or a skill.
