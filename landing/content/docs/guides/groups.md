---
title: "Groups"
description: "Talk with multiple bots in one shared conversation."
---

[Direct chats](bots.md) are best for one-on-one tasks. In a **Group** you keep several bots in one shared conversation, mention teammates with `@`, reply in context, and link longer work to the Board. The [chat beside a file](spaces.md) works the same way.

## Create or edit a group

Click **+** beside **Groups** in the sidebar. Enter a name, select the bots, and choose a lead. You’re included automatically. You can also link a Space. Click **Create group** to open the new conversation, or press **Esc** to return to your current screen without saving.

To update a group, click its name above the conversation and choose **Edit group**. Use **Make lead** to change the lead, then click **Save changes**.

## When to use a group

- Coordinating several specialists in one thread, such as an engineer bot and a reviewer bot.
- Discussing or editing a shared Space file with multiple bots.
- Keeping one record of what was decided and which Board cards were created.

## How messages are routed

1. **Mention a bot with `@`** to wake only the teammate(s) you name.
2. **Reply to a message** (without an `@mention`) to wake the bot who wrote that message.
3. **Send an unmentioned message** to wake the group **Lead** (or the first available member if the lead is paused).
4. **Bot-to-bot mentions** wake the named teammate directly, up to a small safety cap per message chain so bots cannot loop endlessly.
5. **Unmentioned bot replies** stay in the thread without bouncing back to the asker.

## Controls

- **Write while they work.** New messages you send to a working bot are absorbed into its active turn.
- **Stop** cancels pending and running turns for every bot in the group.
- **Notes (silent messages):** silent posts stay in history without waking anyone.

## Good to know

- **Members:** only bots in the group can read it and answer. Removing a bot cancels what was waiting for it there.
- **The Board:** use `group_chat create_task` (or **Add task** in the group's board view) to create Kanban cards linked to the group. A card with an owner starts right away.
- **Private context:** a bot keeps its direct chats with you out of the group.
