---
title: "Groups"
description: "Talk with multiple bots in one shared conversation."
---

[Direct chats](bots.md) are best for one-on-one conversations. In a **Group** you keep several bots in one shared conversation, mention teammates with `@`, and reply in context. Bots can also decide to create a group when multi-bot coordination benefits from a shared thread. The [chat beside a file](spaces.md) works the same way.

## Create or edit a group

Click **+** beside **Groups** in the sidebar. Enter a name, select the bots, and choose a lead. You’re included automatically. You can also link a Space. Click **Create group** to open the new conversation, or press **Esc** to return to your current screen without saving.

To update a group, click its name above the conversation and choose **Edit group**. Use **Make lead** to change the lead, then click **Save changes**.

## When to use a group

- Coordinating several specialists in one thread, such as an engineer bot and a reviewer bot.
- Discussing or editing a shared Space file with multiple bots.
- Keeping one shared record of what was decided across the team.

## How messages are routed

1. **Mention a bot with `@`** to wake the available members you name. To choose who coordinates, write **lead: @slug**. Otherwise the named lead coordinates, or the first available bot you mention.
2. **Reply to a message** (without an `@mention`) to wake the bot who wrote that message. Reply directly to a task question to resume the waiting task without starting a separate chat turn.
3. **Send an unmentioned message** to wake the group **Lead** when available. If the lead is paused, you’ll see a note asking you to mention an available member.
4. **Bot-to-bot mentions** wake the named teammate directly, with a shared limit of 12 turns per request across groups and replies, including the initial turns. A silent notice explains when a repeat or the limit blocks a mention.
5. **Bot posts and replies without mentions** stay in the thread without waking anyone. Mentions inside Markdown quotes and code are ignored.

## Controls

Active bots share one row above the message box in groups and file chats. One bot shows its name. When several are active, up to three portraits appear beside the total. Hover for names and available progress details. The row disappears when all turns finish.

- **Write while they work.** Each new message you send queues a separate turn.
- **Stop** cancels pending and running group turns. Independent tasks continue. Send a new request to start another discussion.
- **Long results.** Results over 32,000 characters appear as a preview. Open Board to read the full task result.
- **Notes (silent messages):** silent posts stay in history without waking anyone.

## Good to know

- **Members:** only bots in the group can read it and answer. Removing a bot cancels what was waiting for it there.
- **Private context:** a bot keeps its direct chats with you out of the group.
