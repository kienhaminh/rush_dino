---
title: "Bots & Roles"
description: "Configure Dino and peer teammates with plain-language instructions, model tiers, and scoped tools."
---

RushDino starts with **Dino** (Main), your primary assistant. Whenever a workflow benefits from a specialist — such as a code reviewer, researcher, or writer — you can add peer teammates.

## Dino and peer teammates

```mermaid
flowchart LR
  Operator["You (Operator)"] --> Dino["Dino (Main)"]
  Dino <-->|Direct message| Peer["Peer Teammate"]
  Peer <-->|Group chat| Other["Another Peer"]
  Operator -. Direct chat .-> Peer
```

- **Main conversation:** Talk to Dino in one continuous thread. Dino is an equal peer bot except it cannot be deleted, and serves as the default landing chat.
- **Direct chats:** Open a private conversation with any peer teammate when you want to work with them one-on-one.
- **Group chats:** Bots can create or use a shared thread when several teammates need to coordinate — see [Groups](groups.md).

Dino and teammates reply concisely in their own voices, group related thoughts into short paragraphs, and lead with the revised text when you ask for a rewrite. Structured tables, data, code, and images are placed in clean standalone blocks so they render on their own inside the message thread. The copy button at a table's top right copies its contents, ready to paste into a spreadsheet. A table too wide for the chat scrolls sideways, and the button beside it opens the whole table. When a bot needs a decision from you on Desktop, it asks one question with a few choices instead of a plain-text list. Pick a choice, or answer in your own words in the chat box. Anything you would type, such as a name or a link, the bot asks in its message and you reply in the chat.

## Bot details

Select a bot in the left sidebar, then click its name above the chat, or the button at the top right of the window, to open the right sidebar. The same button hides it. Hover over the name or label to reveal its edit icon. The **Personality** row previews the first line of the bot's personality. Click the row to read or edit the full text.

Click the portrait to choose a dinosaur and skin color. Hover over an idle portrait for a greeting. While the bot works, the portrait shows what it's doing.

A thought bubble means the bot is thinking. A magnifying glass means it's searching, and an open book means it's reading. When the bot writes, a pencil draws short strokes and lifts between them. Paired speech bubbles show a conversation or handoff. Chat shows the current step as text. On older servers, teammates may show the book while searching.

In the bot list, the small portraits of bots at work move, so you can see at a glance who is busy. Every other portrait keeps still until you hover over it. With **Reduce Motion** enabled, all portraits show a still pose for each activity. A badge in the bot list means a bot needs your attention.

The sidebar ends with **Configuration** (Personality, Telegram, and Model when a model provider is connected). With **Developer mode** enabled, open a message's trace directly from the chat.

## Creating a teammate

Click **+** beside **Bots** in the sidebar (**New bot**), or ask Dino to create the teammate for you. In Desktop, **New bot** sets the bot's name and portrait; you then refine its role, personality, sources, rules, model tier, and assigned skills in chat or bot settings:

1. **Name & identity** — a clear role such as *Reviewer*, *Researcher*, or *Release Helper*, plus a portrait and color.
2. **Personality & Bot Rules** — a concise personality alongside plain-language rules describing what the bot owns, what it may decide, and when it should escalate. Teammates also maintain private Bot Notes learned across turns.
3. **Model tier & profile** — configure a fast model for quick checks or a deeper reasoning model for complex work (see [Models & Providers](../models/providers.md)).
4. **Assigned skills** — attach installed skills the bot loads on demand when relevant.

A bot starts with the current conversation and a small set of tools for that environment. It can discover additional permitted tools and [skills](skills.md) as needed. Team rosters, Context Map results and excerpts from other private chats are no longer added to every new chat. Mention the task or conversation you want the bot to look up.

## Connecting tools

Open **Settings → Connectors**. Choose **Apps** to add a listed service such as Gmail or GitHub, or **MCP servers** to add a server by address. Each tab remembers its own search while you switch between them.

Connected tools are available to every bot. Use the menu beside a connection to manage it or remove it.

## Peer coordination & live awareness

All bots (including **Dino**) operate as equal peers with no hierarchy or Kanban board. They coordinate directly through:

- **Direct teammate messages (`message_bot`):** One-to-one requests, handoffs, questions, review requests, deliverables, or blockers.
- **Optional group chats:** Bots decide on their own when multiple teammates need a shared room — see [Groups](groups.md).
- **Team lookup:** Bots can look up teammates and linked work when they need help or context.
- **Mid-turn teammate updates:** While a bot is running, incoming direct messages and `@mention` posts from teammates are absorbed between tool rounds so bots react without waiting for the turn to end. These updates are strictly separate from your own operator instructions.
- **Soft file/directory overlap guard:** Before editing or writing a file another active bot recently modified in the same file or folder, the first attempt pauses with a heads-up naming that teammate so the bots can check in with each other first; retrying proceeds normally.

You can ask any bot to coordinate with teammates:

> Read the notes from this week's interviews. Draft a short brief, link each finding to its source, and ask the reviewer to flag anything the notes don't support. Save the draft for me to read.

In a bot's chat, the messages bots send each other between two replies show as one line in the header of the reply they led to, such as **Architect and Builder · 3 messages**. Select the line to see each message with its time and first line, and select a message to open the other bot's chat. Messages that no reply has followed yet show as one line of their own.

### How bots check their work

A bot tests a result before it says the work is done, in the way that fits the work:

- **Code and data:** it runs the tests, or writes a small script that works the result out another way.
- **An app or a web page:** it runs it and looks at pictures of it, at the size of a computer and of a phone. RushDino also tells the bot about script errors and about a page that runs past the edge of the screen. The bot opens it in a browser of its own, without your sign-ins. It needs a model that can see pictures, and bots on the Antigravity CLI can't see them yet.
- **A document, research or a change in another service:** it opens the saved file, the source or the service again.

A bot picks its own checks, so ask for one when it matters: "Test it with an empty list too."

### GitHub connector sign-in

Bots can use GitHub tools through the GitHub connector in **Settings → Connectors** using the GitHub account signed in on the server's computer (or `RUSHDINO_GITHUB_TOKEN` when set). Choose **Sign in** on GitHub there, enter the one-time code on GitHub, and approve (or run `gh auth login`). Limit that account to the intended repositories and keep branch protection in place.

## Deleting a teammate

Deleting a peer teammate permanently removes its profile, private workspace, and one-on-one chat history (its Desktop direct chat and any paired Telegram DMs). Shared group chats, channels, and inter-bot message history are preserved. Main (**Dino**) cannot be deleted.

## Heartbeat & silent recovery

Main and eligible peer bots wake periodically through **Heartbeat** when SQLite shows pending work or backlog changes (zero model tokens when idle or unchanged during cooldown). Bots inspect their current work and backlog using their normal tools and stay silent unless something needs your attention. Orphaned crashed runs are cleared automatically by the crash watchdog. Configure Heartbeat scheduling and watchdog intervals in **Settings › Background**. See [Routines & Schedules](routines.md#heartbeat--crash-watchdog) for details.

## Async subagents (`fresh` and `fork`)

For focused parallel subtasks within a single conversation, bots can spawn child subagents via the `subagent` tool:

- **`fresh` (default):** Starts from a lean isolated background prompt for independent checks or research.
- **`fork`:** Clones the parent conversation's completed prompt prefix (preserving cache breakpoints) and appends only the subtask without modifying the parent history.
- **`read_only` mode:** Restricts the child strictly to read-only tools (no file writes, edits, shell commands, or state mutations).
- **Guardrails:** Subagents run at depth 1 (cannot nest), inherit outside-source taint and Space folder fences, cannot interrupt you with input cards or `send_user`, and are capped by `limits.max_concurrent_subagents` (default `4`, tunable in **Settings › Background**). While active, they appear in a quiet inline strip above the chat composer with a one-click **Stop** button.
