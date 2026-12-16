---
title: "Bots & Roles"
description: "Configure Dino and peer teammates with plain-language instructions, model tiers, and scoped tools."
---

RushDino starts with **Dino** (Main), your primary assistant. Whenever a workflow benefits from a specialist — such as a code reviewer, researcher, or writer — you can add peer teammates.

## Dino and peer teammates

```mermaid
flowchart LR
  Operator["You (Operator)"] --> Dino["Dino (Main)"]
  Dino -->|Delegate task| Peer["Peer Teammate"]
  Peer -->|Result / Review| Dino
  Operator -. Direct chat .-> Peer
```

- **Main conversation:** Talk to Dino in one continuous thread. Dino answers directly or delegates subtasks to teammates and brings the answer back in its own voice.
- **Direct chats:** Open a private conversation with any peer teammate when you want to work with them one-on-one.
- **Group chats:** Bring multiple bots into a shared thread — see [Groups](groups.md).

Dino and teammates keep their own voices and group related thoughts into short paragraphs. When you ask for a rewrite, they lead with the revised text. You can ask for a specific format or an explanation of the changes.

## Bot details

Select a bot in the left sidebar, then click its name above the chat to open the right sidebar. Hover over the name or label to reveal its edit icon. The **Personality** row previews the first line of the instructions. Click the row to read or edit the full text.

Click the portrait to choose a dinosaur and skin color. Hover over an idle portrait for a greeting. Keep the pointer there for a little over a second and the dinosaur turns all the way around once. Move away and hover again to replay it. When work starts, the portrait switches back to the bot's activity.

A thought bubble means the bot is thinking. A magnifying glass means it's searching, and an open book means it's reading. When the bot writes, a pencil draws short strokes and lifts between them. Paired speech bubbles show a conversation or handoff. Chat shows the current step as text. On older servers, teammates may show the book while searching.

Only the portrait in this panel animates. With **Reduce Motion** enabled, the portrait shows a still pose for each activity. The bot list keeps still portraits and shows a badge when a bot needs your attention.

The sidebar ends with **Setup** when a model provider is connected. With **Developer mode** enabled, open a message's trace directly from the chat.

## Creating a teammate

Each bot in your roster has four core settings:

1. **Name & identity** — a clear role such as *Reviewer*, *Researcher*, or *Release Helper*.
2. **Instructions** — plain-language rules describing what the bot owns and how it should respond.
3. **Model tier** — assign a fast model for quick checks or a deeper reasoning model for complex work (see [Models & Providers](../models/providers.md)).
4. **Tool permissions** — choose which tools and folders the bot is allowed to access.

## Connecting tools

Open **Settings → Connectors**. Choose **Apps** to add a listed service such as Gmail or GitHub, or **MCP servers** to add a server by address. Each tab remembers its own search while you switch between them.

Connected tools are available to every bot. Use the menu beside a connection to manage it or remove it.

## Task handoffs & Board cards

You can ask Dino to hand work off between bots:

> Read the notes from this week's interviews. Draft a short brief, link each finding to its source, and ask the reviewer to flag anything the notes don't support. Save the draft for me to read.

For multi-step or tracked assignments, bots can create and update **Kanban board cards**, wait on dependencies or document reviews, and report back once the card completes.

When a bot marks its assigned task **Done**, its direct manager receives a request to check the result. The manager can inspect the notes and expected proof, ask for corrections or confirm the result. A confirmed task stays visible for at least seven days after confirmation. The server checks at startup and hourly, then permanently removes eligible tasks and their notes.

Reopening a task or changing its assignee, title, description or expected proof clears the confirmation. Unconfirmed tasks, including older Done cards and tasks without a manager, stay on the board. Cleanup also preserves cards linked to document reviews, child tasks, active waits or outstanding assignment messages.

To remove a finished task manually, open its card in **Board → Done**, select the trash icon and confirm **Delete task**. This permanently removes the task from the server for everyone. Closing the details panel keeps the task on the board. If the task has been reopened, the server rejects the deletion.

## Deleting a teammate

Deleting a peer teammate permanently removes its profile, private workspace, and one-on-one chat history (its Desktop direct chat and any paired Telegram DMs). Shared group chats, channels, and inter-bot task history are preserved. Main (**Dino**) cannot be deleted.
