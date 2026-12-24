---
title: "Groups"
description: "Write once in a shared chat and let the bots split the work."
---

[Direct chats](bots.md) are best for one-on-one tasks. In a **Group** you write once, and the bots whose role it touches answer, divide the work among themselves and get it done. The [chat beside a file](spaces.md) works the same way.

## Create or edit a group

Click **+** beside **Groups** in the sidebar. Enter a name, select the bots, and choose a lead. You’re included automatically. You can also link a Space. Click **Create group** to open the new conversation, or press **Esc** to return to your current screen without saving.

To update a group, click its name above the conversation and choose **Edit group**. Use **Make lead** to change the lead, then click **Save changes**.

## When to use a group

- Work with parts for different roles, such as a song that needs words, drums and a cover.
- Reviewing a deliverable from several angles, such as an engineer bot and a reviewer bot.
- Keeping one record of what was decided and who did what.

## What happens when you write

1. **The right bots wake up.** A quick read of your message picks the bots whose role it concerns, at most four. The others stay silent. A question or a small change goes to one bot. When **TypeSafe (Jev)** is connected in **Settings → Providers**, Jev scores every bot against your message in one call. Otherwise the lead's fast model reads it.
2. **Each takes a part.** The bots speak one at a time, best fit first, so each reads what the others took. A part has one owner.
3. **They start at once.** Parts that do not depend on each other run side by side. A part that needs another one first starts by itself when that one is done.
4. **They help each other.** A bot that needs something, or sees a mistake in a teammate's part, names that teammate with `@`. It can write while it works, for example to agree on a format the others build on, and it hears what you and its teammates write in the meantime. Only the owner changes a part.
5. **The lead sums up.** When every part is done, the lead opens or runs the whole result, looks hardest at the parts nobody says were tested, and posts one message. If something is wrong, it sends the part back to its owner and looks again once it is fixed. If one bot did all the work, it reports itself.

The list above the chat box shows who holds which part and how far it is.

## Steer the work

- **Name a bot with `@`** to wake only that one.
- **Write while they work.** Your message goes straight to the bots at work. They take it into account without starting over.
- **Stop** ends every bot in this chat. Your next message starts afresh.
- **A question for you** waits in the chat while the other parts go on.
- **After 24 bot turns** for one message, the group stops, tells you what is unfinished and asks whether to go on.
- **If a bot fails,** it tries again after half a minute, from what it already has. If that fails too, its part goes to the next bot that fits, picked the same way, or to the lead. If that bot cannot finish it either, the part waits for you.

## Good to know

- **Members:** only bots in the group can read it and answer. Removing a bot cancels what was waiting for it there.
- **The Board:** parts are cards on the Kanban board. A card you give to a member there starts at once.
- **Private context:** a bot keeps its direct chats with you out of the group.
