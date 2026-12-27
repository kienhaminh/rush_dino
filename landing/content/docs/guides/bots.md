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

Select a bot in the left sidebar, then click its name above the chat, or the button at the top right of the window, to open the right sidebar. The same button hides it. Hover over the name to reveal its edit icon. Ask Dino to change the job title. Under **Instructions**, click **Edit** to review or change the bot's Markdown instructions.

Click the portrait to choose a dinosaur and skin color. Hover over an idle portrait for a greeting. While the bot works, the portrait shows what it's doing.

A thought bubble means the bot is thinking. A magnifying glass means it's searching, and an open book means it's reading. When the bot writes, a pencil draws short strokes and lifts between them. Paired speech bubbles show a conversation or handoff. Chat shows the current step as text. On older servers, teammates may show the book while searching.

In the bot list, the small portraits of bots at work move, so you can see at a glance who is busy. Every other portrait keeps still until you hover over it. With **Reduce Motion** enabled, all portraits show a still pose for each activity. A badge in the bot list means a bot needs your attention.

The sidebar ends with **Configuration** (Instructions, Telegram, and Model when a model provider is connected). With **Developer mode** enabled, open a message's trace directly from the chat.

## Creating a teammate

Ask Dino for a lasting role in your own words. For example, “I'd like someone on the team to review drafts before I publish.” You can also click **+** beside **Bots** in Desktop, choose a name and portrait, and fill in **Job title (optional)** if you want a label beside the name.

Tell Dino what decision you need help with and what could go wrong. For example, “I want to know which customer messages need my attention first. A checkout outage can be urgent even if the customer sounds calm.” Dino can turn that distinction into a specific instruction for your teammate.

- Give your teammate a unique personal name such as *Mai*. Dino sets the name and job title separately. Each can have up to 40 characters on one line. A hyphen within a name like *Jean-Luc* is fine.
- By default, Dino uses one or two English words for the title. For example, *Developer* may be enough for one bot. With two, *Web Developer* and *iOS Developer* help you choose. You can specify the exact title or ask for titles in another language.
- Use **Instructions** for the bot’s role, working style, sources, decisions and when to ask you. Teammates can use the public title and one-line description to find the right person.
- Assign installed skills only when needed. You can also choose a [model tier or profile](../models/providers.md).

## Editing a teammate

Name the teammate and describe what should change.

- “Change Mai’s title to Senior Editor” changes the label beside her name. Her instructions and permissions stay the same.
- “From now on, have Mai check claims against the sources and leave style edits to me” changes her instructions. Dino can also update her description so teammates know when to involve her.
- For a single assignment, send the draft to Mai directly.

For a preference, say when it applies. “Usually suggest alternative headlines during a full review” leaves room for a spelling-only request. Try both requests in separate chats to check how Mai responds.

Dino reads the current profile, edits the requested fields and checks the saved result. If someone edited the same profile in the meantime, Dino can re-read it and merge your request. You can check the name, title and instructions in the right sidebar. A bot keeps its temperament once assigned.

## What a bot sees

Each bot starts with its own Markdown profile (`instructions.md`). RushDino supplies the current name under `# Identity`. Plain text appears under `## Instructions`. You can supply your own headings such as `## Role` and `## Approach`. Leave out the generated name and shared system headings. A rename updates the introduction automatically. Existing **Bot Rules** move into this document on upgrade.

The bot's instructions come first, followed by shared operating instructions and guidance for the current chat. The title and description stay out of the bot's system prompt. Pinned instructions, active policies and explicitly selected skills still apply.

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
