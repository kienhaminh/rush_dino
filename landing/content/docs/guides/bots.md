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

Select a bot in the left sidebar, then click its name above the chat to open the right sidebar. Hover over the name, label or personality there to reveal its edit icon. Only the portrait in this panel animates while the bot works. Chat shows the current step as text.

The sidebar ends with **Setup** when a model provider is connected. With **Developer mode** enabled, open a message's trace directly from the chat.

## Creating a teammate

Each bot in your roster has four core settings:

1. **Name & identity** — a clear role such as *Reviewer*, *Researcher*, or *Release Helper*.
2. **Instructions** — plain-language rules describing what the bot owns and how it should respond.
3. **Model tier** — assign a fast model for quick checks or a deeper reasoning model for complex work (see [Models & Providers](../models/providers.md)).
4. **Tool permissions** — choose which tools and folders the bot is allowed to access.

## Task handoffs & Board cards

You can ask Dino to hand work off between bots:

> Read the notes from this week's interviews. Draft a short brief, link each finding to its source, and ask the reviewer to flag anything the notes don't support. Save the draft for me to read.

For multi-step or tracked assignments, bots can create and update **Kanban board cards**, wait on dependencies or document reviews, and report back once the card completes.
