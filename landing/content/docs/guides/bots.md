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

Dino and teammates reply concisely in their own voices, group related thoughts into short paragraphs, and lead with the revised text when you ask for a rewrite. Structured tables, data, code, and images are placed in clean standalone blocks so they render in dedicated cards inside the message thread. When a bot needs a concrete choice or structured details from you on Desktop, it sends an interactive single-select, multi-select, or form card instead of a plain-text list.

## Bot details

Select a bot in the left sidebar, then click its name above the chat to open the right sidebar. Hover over the name or label to reveal its edit icon. The **Personality** row previews the first line of the instructions. Click the row to read or edit the full text.

Click the portrait to choose a dinosaur and skin color. Hover over an idle portrait for a greeting. When work starts, the portrait switches back to the bot's activity.

A thought bubble means the bot is thinking. A magnifying glass means it's searching, and an open book means it's reading. When the bot writes, a pencil draws short strokes and lifts between them. Paired speech bubbles show a conversation or handoff. Chat shows the current step as text. On older servers, teammates may show the book while searching.

Only the portrait in this panel animates. With **Reduce Motion** enabled, the portrait shows a still pose for each activity. The bot list keeps still portraits and shows a badge when a bot needs your attention.

The sidebar ends with **Configuration** (Personality, Telegram, and Model when a model provider is connected). With **Developer mode** enabled, open a message's trace directly from the chat.

## Creating a teammate

Each bot in your roster has four core settings:

1. **Name & identity** — a clear role such as *Reviewer*, *Researcher*, or *Release Helper*.
2. **Instructions** — plain-language rules describing what the bot owns and how it should respond. Teammates can also maintain persistent self-rules learned from recurring lessons across turns.
3. **Model tier** — assign a fast model for quick checks or a deeper reasoning model for complex work (see [Models & Providers](../models/providers.md)).
4. **Tool permissions & assigned skills** — choose which tools and folders the bot can access, plus assigned skills it loads on demand when relevant.

## Connecting tools

Open **Settings → Connectors**. Choose **Apps** to add a listed service such as Gmail or GitHub, or **MCP servers** to add a server by address. Each tab remembers its own search while you switch between them.

Connected tools are available to every bot. Use the menu beside a connection to manage it or remove it.

## Task handoffs & Board cards

Teammates collaborate across **Inbox**, **Kanban board cards**, and [Groups](groups.md) with awareness of the live team roster. Inbox messages carry explicit intent — such as requests, handoffs, questions, review requests, deliverables, or blockers — so bots verify evidence, flag *Must-fix* vs *Optional* issues in reviews, and report back without duplicate acknowledgements.

You can ask Dino to hand work off between bots:

> Read the notes from this week's interviews. Draft a short brief, link each finding to its source, and ask the reviewer to flag anything the notes don't support. Save the draft for me to read.

For multi-step or tracked assignments, bots can create and update **Kanban board cards**, wait on dependencies or document reviews, and report back once the card completes. Active tasks appear on the Board across **To do**, **In progress**, and **Needs you**, while finished (**Done**) tasks leave the board.

When a bot marks its assigned task **Done**, its direct manager receives a request to check the result. The manager can inspect the notes and expected proof, ask for corrections or confirm the result. A confirmed task is retained on the server for at least seven days after confirmation before automated hourly/startup cleanup permanently removes eligible tasks and their notes.

Reopening a task or changing its assignee, title, description or expected proof clears the confirmation. Unconfirmed tasks and tasks without a manager are not expired automatically, and cleanup also preserves cards linked to document reviews, child tasks, active waits or outstanding assignment messages.

## Deleting a teammate

Deleting a peer teammate permanently removes its profile, private workspace, and one-on-one chat history (its Desktop direct chat and any paired Telegram DMs). Shared group chats, channels, and inter-bot task history are preserved. Main (**Dino**) cannot be deleted.
