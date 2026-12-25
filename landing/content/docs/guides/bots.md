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

## Connecting tools

Open **Settings → Connectors**. Choose **Apps** to add a listed service such as Gmail or GitHub, or **MCP servers** to add a server by address. Each tab remembers its own search while you switch between them.

Connected tools are available to every bot. Use the menu beside a connection to manage it or remove it.

## Task handoffs & Board cards

Teammates collaborate across **Inbox**, **Kanban board cards**, and [Groups](groups.md) with awareness of the live team roster. Inbox messages carry explicit intent — such as requests, handoffs, questions, review requests, deliverables, or blockers — so bots verify evidence, flag *Must-fix* vs *Optional* issues in reviews, and report back without duplicate acknowledgements.

You can ask Dino to hand work off between bots:

> Read the notes from this week's interviews. Draft a short brief, link each finding to its source, and ask the reviewer to flag anything the notes don't support. Save the draft for me to read.

In a bot's chat, the messages bots send each other between two replies show as one line in the header of the reply they led to, such as **Architect and Builder · 3 messages**. Select the line to see each message with its time and first line, and select a message to open the other bot's chat. Messages that no reply has followed yet show as one line of their own.

For multi-step or tracked assignments, bots can create and update **Kanban board cards**, wait on dependencies or document reviews, and report back once the card completes. When Main splits a card over several bots, each result comes back to Main, and you hear from it once the last one is in or when a decision is yours. Open **Board** in the sidebar to check progress while bots work.

### Track work on the Board

The Board and List show four task statuses.

- **To do** includes tasks ready to start.
- **In progress** includes work waiting on another bot, a dependency or a document review.
- **Needs you** shows requests for a decision. Reply on the card to let the bot continue.
- **Completed** shows recently finished work. Select **Reopen** to return a card to To do.

Use **Today**, **Last 7 days**, **Last 30 days** or **All time** to choose a creation period in UTC. Totals include archived cards and counts of deleted completions. The main columns contain live, unarchived cards. Use **Archived** to find older results. Search by title, task ID, label or description. In List, select a column to sort or group by status, assignee or priority.

Bots can register a trigger for a dependency to finish, a document review to be decided or a participant to reply. The server wakes the assigned bot when that event occurs. Other comments leave the trigger intact. A bot that a comment names with `@` can read that card and answer on it, also when the card belongs to another bot. Internal questions between bots stay out of operator alerts. A deadline never grants approval.

### How bots check their work

A bot tests a result before it says the work is done, in the way that fits the work:

- **Code and data:** it runs the tests, or writes a small script that works the result out another way.
- **An app or a web page:** it runs it and looks at pictures of it, at the size of a computer and of a phone. RushDino also tells the bot about script errors and about a page that runs past the edge of the screen. The bot opens it in a browser of its own, without your sign-ins. It needs a model that can see pictures, and bots on the Antigravity CLI can't see them yet.
- **A document, research or a change in another service:** it opens the saved file, the source or the service again.

To close a card, a bot says what it tested and what came out. A bot that leaves this out gets the card back once. If it still can't say, the card closes without it, so that work never gets stuck, and whoever reviews the result is told. The answer is in the card's comments, after **Checked:**.

A bot picks its own checks, so ask for one when it matters: "Test it with an empty list too."

### Review and merge a pull request

Select a card to compare **Deliverables** with the **Summary** and **Evidence**. When a bot asks for your input, check the request below the title. Choose **Reply** on a highlighted comment to answer it in context.

Bots can submit links when completing a task. Choose **Add evidence** for the first link or **Add link** for another web page, commit, document or pull request. A link to a file in a Space opens that file. Use links without embedded credentials or access tokens. Anyone with access to the card may see its links.

The server works on GitHub.com pull requests as the GitHub account signed in on the server's computer, the one the GitHub CLI (`gh`) uses. Nothing is registered in RushDino. If that computer is not signed in, choose **Sign in to GitHub** under the task's pull requests, or **Sign in** on GitHub in **Settings → Connectors**, then enter the one-time code on GitHub and approve. You can also run `gh auth login` there. The environment variable `RUSHDINO_GITHUB_TOKEN`, when set on the server, takes precedence. The GitHub connector gives bots GitHub's tools as the same account. Limit that account to the intended repositories and keep branch protection in place.

While a task is not archived, the server reads its linked pull requests from GitHub every minute. The card and the evidence row show the most pressing state, such as **Checks failing**, **Changes requested**, **Needs review** or **Ready to merge**. The task history records when checks fail or pass again, a review arrives, conflicts appear, or the pull request is merged or closed on GitHub.

1. Attach the canonical URL, for example `https://github.com/owner/repo/pull/42`.
2. Select the pull request on the card, or **Review** beside the evidence link. The dialog leads with what it does, its state, its size and **Merge…**. Open **Checks**, **Changes** or **Conversation** for the details, or choose **Open on GitHub** to read the full diff.
3. Choose **Review…**, write a note and choose **Comment**, **Request changes** or **Approve**. GitHub does not let an account approve or request changes on a pull request it opened. When bots push with the same account, comment or merge instead.
4. Choose **Ready for review** for a draft, or **Update branch** when the pull request is behind its base.
5. Choose **Merge…**, pick a merge method enabled by the repository and confirm **Merge on GitHub**. Merging appears once GitHub reports the pull request open and clean, with required reviews and checks done. If the commit or destination changes, refresh and review again.

Each action is recorded in the task history.

Merging and completing a task are separate actions. A bot manager can verify the result and request changes. Reopening or editing the assignment or deliverables clears the confirmation.

### Automatic archiving and cleanup

Configure **Task retention** in **Settings → Server**. The server checks at startup and hourly. The default ages are measured from completion.

| Age | What happens |
| --- | --- |
| 7 days | The card moves into Archived with its evidence. |
| 90 days | Eligible cards lose older activity. The latest comment thread, summary and evidence remain. |
| 180 days | Eligible cards and their remaining notes are deleted. Daily completion counts remain. |

Choose **Keep** to protect history from automatic cleanup. Kept cards still move into Archived. Cards already completed at upgrade start with Keep enabled. Pending verification, unresolved linked pull requests, disputes, recent activity and dependencies can delay cleanup. The cleanup only removes task records and history. Files in Spaces and work hosted on GitHub remain available.

## Deleting a teammate

Deleting a peer teammate permanently removes its profile, private workspace, and one-on-one chat history (its Desktop direct chat and any paired Telegram DMs). Shared group chats, channels, and inter-bot task history are preserved. Main (**Dino**) cannot be deleted.

## Heartbeat & silent recovery

Main and eligible peer bots wake periodically through **Heartbeat** when SQLite shows pending work or backlog changes (zero model tokens when idle or unchanged during cooldown). Bots inspect their current work and backlog using their normal tools and stay silent unless something needs your attention. Orphaned crashed runs are cleared automatically by the crash watchdog. Configure Heartbeat scheduling and watchdog intervals in **Settings › Background**. See [Routines & Schedules](routines.md#heartbeat--crash-watchdog) for details.

## Async subagents (`fresh` and `fork`)

For focused parallel subtasks within a single conversation, bots can spawn child subagents via the `subagent` tool:

- **`fresh` (default):** Starts from a lean isolated background prompt for independent checks or research.
- **`fork`:** Clones the parent conversation's completed prompt prefix (preserving cache breakpoints) and appends only the subtask without modifying the parent history.
- **`read_only` mode:** Restricts the child strictly to read-only tools (no file writes, edits, shell commands, or state mutations).
- **Guardrails:** Subagents run at depth 1 (cannot nest), inherit outside-source taint and Space folder fences, cannot interrupt you with input cards or `send_user`, and are capped by `limits.max_concurrent_subagents` (default `4`, tunable in **Settings › Background**). While active, they appear in a quiet inline strip above the chat composer with a one-click **Stop** button.
