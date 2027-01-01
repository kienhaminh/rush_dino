---
title: "Bots & Roles"
description: "Configure Dino and peer teammates with plain-language instructions, model tiers, and scoped tools."
---

RushDino starts with **Dino** (Main), your primary assistant. Whenever a workflow benefits from a specialist — such as a code reviewer, researcher, or writer — you can add peer teammates.

## Dino and peer teammates

```mermaid
flowchart LR
  Operator["You (Operator)"] --> Dino["Dino (Main)"]
  Dino -->|Create / Assign| Tasks["Shared Task Queue"]
  Tasks -->|Self-pick with resource locks| Peer["Peer Teammate"]
  Operator -. Direct chat .-> Peer
```

- **Main conversation:** Talk to Dino in one continuous thread. Dino is an equal peer bot except it cannot be deleted, starts with full permissions, and serves as the default landing chat.
- **Direct chats:** Open a private conversation with any peer teammate when you want to work with them one-on-one.
- **Shared tasks & permissions:** Coordinate parallel specialists with full scope, dependencies, and resource locks — see [Tasks & Permissions](tasks.md).

Dino and teammates reply concisely in their own voices, group related thoughts into short paragraphs, and lead with the revised text when you ask for a rewrite. Structured tables, data, code, and images are placed in clean standalone blocks so they render on their own inside the message thread. The copy button at a table's top right copies its contents, ready to paste into a spreadsheet. A table too wide for the chat scrolls sideways, and the button beside it opens the whole table.

In a direct Desktop chat, a bot can include two to six choices in a message. Tap a choice to send its label as a new message, or type your own reply. The bot can continue independent work while you decide.

Direct desktop requests use the same permission checks for every bot. A title never grants access to another bot’s schedules or unrestricted chat history. Use Settings to recover a paused bot.

## Messages and attachments

In Desktop chat, the bot’s avatar moves while you wait for the first update. During longer tasks, the status below the conversation can show what the bot is doing in your language. It changes as the bot moves to a new step. Quick replies may skip these updates.

In a direct Desktop chat, Dino and teammates normally send a note separately, followed by one message per attachment. When several messages arrive together, Desktop pauses a little longer after text than after a file. The sidebar follows the message on screen while Desktop prepares the next media preview. Opening a chat shows its history immediately. You can ask for everything in a single message. Small uploaded videos show a still frame and audio files show a waveform before playback. Select Play beside a video or audio attachment to listen or watch in the chat. Pause or drag the timeline to move through it. Starting another clip pauses the first. Select the filename to open it separately. Files sent from a bot’s server workspace are saved as snapshots in the conversation. My Space links open the file on your device.

Bots use `send_user` for these messages. Intelligent UI also works in Markdown with a fenced `ui` block. Telegram uses text replies and its own channel tools for media.

## Tasks

Ask Dino or any permitted bot to create background work in the shared **Tasks** queue (`Cmd+6`). Each task carries a self-contained `scope`, `acceptance_criteria`, optional `depends_on` prerequisites, and `resources` locks so parallel peers never overwrite the same files or targets.

Idle bots match and pick eligible tasks automatically, or you can target a specific bot with `assigned_to`. Each task runs in an isolated session, compacts mid-loop automatically if context grows large (effective window capped at 500k tokens), and reports the finished result back to the originating chat. See [Tasks & Permissions](tasks.md) for permission delegation details.

## Bot details

Select a bot in the left sidebar, then click its name above the chat, or the button at the top right of the window, to open the right sidebar. The same button hides it. Hover over the name to reveal its edit icon. Ask Dino to change the job title. Under **Instructions**, click **Edit** to review or change the bot's Markdown instructions.

Click the portrait to choose a dinosaur and skin color. Hover over an idle portrait for a greeting. While the bot works, the portrait shows what it's doing.

A thought bubble means the bot is thinking. A magnifying glass means it's searching, and an open book means it's reading. When the bot writes, a pencil draws short strokes and lifts between them. Paired speech bubbles show a conversation or handoff. In a direct Desktop chat, press Enter to move text into the conversation immediately. You can type the next message while the server confirms delivery. The bot's avatar and current step appear below the latest message. A subtle highlight moves through the letters from left to right while the bot works, unless Reduce Motion is on. Scroll up and the step stays above the message box. Hover over the row for more detail. On older servers, teammates may show the book while searching.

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

## Agreeing on the work

Dino and teammates start clear requests and assigned tasks directly. When the goal is unclear, they ask a short, open question and wait for your answer before proposing solutions. Say “you decide” to delegate a choice. If a plan puts your goal at risk, they explain why and suggest an alternative.

Bots check important assumptions against the evidence and review the result against your request. They respect agreed checkpoints. For example, “Draft an announcement for our customers” lets Dino start writing. “Suggest a launch plan and wait for my approval” stops at the plan. Required approvals still apply to external or irreversible actions.

Dino keeps agreed goals when you change a detail and checks the evidence when you challenge a recommendation. Bots can involve specialists for independent work or a check that could change the outcome. Ask them to work alone if you prefer.

Asking Dino not to contact anyone still allows public research using non-sensitive queries. Say “use only the material in this chat” to limit research.

When adding a specialist, describe the decisions you want them to own and what a good result looks like. You can review the role before saving. Changing a title alone leaves the duties in place.

## What a bot sees

Each bot starts with its own Markdown profile (`instructions.md`). Dino groups instructions by the decisions the bot makes across tasks. A support bot might have `## Spotting checkout outages` and `## When to alert the on-call team`. Details of today’s outage, who’s investigating and what’s still open stay in the task conversation.

You can choose your own headings or write plain text, which appears under `## Instructions`. If you want a particular report format every time, tell Dino to keep that preference in the instructions.

RushDino supplies the current name under `# Identity`. Leave out the generated name and shared system headings. A rename updates the introduction automatically. Existing **Bot Rules** move into this document on upgrade.

The bot's instructions come first, followed by shared operating instructions and guidance for the current chat. The title and description stay out of the bot's system prompt. Pinned instructions, active policies and explicitly selected skills still apply.

A bot starts with the current conversation and a small set of tools for that environment. It can discover additional permitted tools and [skills](skills.md) as needed. Team rosters, Context Map results and excerpts from other private chats are no longer added to every new chat. Mention the task or conversation you want the bot to look up.

For help with RushDino, bots consult [the online documentation](https://docs.rushdino.app/) using `web_fetch`. This requires internet access.

## Computer control on Mac

In a direct desktop chat, ask the bot to work in an app on a connected Mac running macOS 14 or later. Use a model that can see screenshots. The bot can select a window, inspect controls, take a screenshot, click, drag, scroll, type or press a shortcut. Screenshots can reach your model provider. Close sensitive windows before starting.

**Fast mode.** With a ChatGPT sign-in and GPT-6 Luna, RushDino requests Fast for computer control reviews and follow-up decisions after a computer action. Fast can use more of your subscription allowance. The initial chat request and new messages use normal speed.

**Work in the background.** Leave the target window open and switch to a different app. Ask the bot to work in that window while you keep typing. It can inspect controls, insert text at the current selection, press named buttons, scroll and capture just that window. A separate pointer with the bot’s initials glides between visible buttons. A ring marks each confirmed click. It ignores your clicks and hides behind other windows. Reduce Motion replaces the glide and ripple with a stationary marker.

**Finding a window.** Name the app in your request. If exactly one background window matches, the bot can find it and read its controls and image in one reviewed step. With multiple matches, the bot must select a window separately.

**Live observation.** On a supported desktop, the bot can watch one background window while deciding what to do next. The Mac keeps the newest frame locally and can return an updated picture after a click, text insertion or scroll. Pictures can reach your model provider. If the view changes while the bot decides, RushDino skips the outdated action. When the same window is still available, the bot gets a fresh picture and can decide again. RushDino never replays the skipped action automatically. During computer control, the plates on Dino’s menu bar icon move in sequence. Reduce Motion keeps the indicator still. Use **Stop RushDino** to end capture.

**Updates during a decision.** With GPT-6 on a supported ChatGPT WebSocket connection, RushDino checks the same background window about every 200 ms while waiting for model output. It can send up to three changed views and control lists per decision. These updates use subscription quota. A new view can replace a pending action before it runs. The safety reviewer can check the matching image. An update cannot undo an action that already started. If the connection falls back to HTTP, the bot gets images at tool boundaries only.

**Button sequences.** For predictable steps like a calculation, RushDino can review two to eight button presses together. The Mac checks each button against the same window and stops if a control moves, becomes ambiguous or loses its original identity. Intermediate frames stay on the Mac. The bot gets the final view and a count of confirmed presses. If the sequence stops early, check the result before continuing. Dialogs, decisions and actions with external effects need separate steps.

On compatible desktops, RushDino can review a likely window inspection while the bot decides what to do. This review alone never captures a window. If you request typing followed by a short scroll, a single review can cover both steps. The Mac checks the target and frame again before scrolling. A different direction, distance or window requires a new review.

Background actions use macOS Accessibility. Some apps lack support or bring themselves forward when a button is pressed. RushDino checks for focus changes and stops the action if it detects one. Check the result before retrying. If you switch to the target app, the bot can’t keep operating it in the background.

**Foreground control.** Give explicit permission for tasks that require the shared mouse or keyboard, such as dragging or using shortcuts. For example, ask the bot to fill a search field in the current window and show the results. The bot can read accessible controls and press a named button. Button IDs expire after 30 seconds, a new inspection or a press attempt. Apps that expose few controls may need a screenshot instead.

The bot can group up to eight predictable steps in one window. RushDino checks the whole sequence before it starts, then checks the target on the Mac before each step. An interrupted sequence may already have made changes. Check the app before repeating it.

During a sequence the Mac temporarily captures the selected display. Intermediate frames stay on the Mac. By default it sends a final screenshot only if pixels changed. The bot can also request a final screenshot every time. Visible labels and screenshots can reach the model provider.

In **System Settings → Privacy & Security**, allow RushDino to use Accessibility and Screen Recording. Allow Input Monitoring if macOS requests it for the stop shortcut. Reopen RushDino after changing permissions.

Only one run can control the Mac at a time. Moving the mouse or typing pauses foreground control only. Use **Resume RushDino** in the menu bar to continue. Press **Escape** or click **Stop RushDino** to stop. A stopped controller stays off until you click **Enable RushDino Control**. An idle session releases control after one minute.

For a website, the bot can use `browser_user` instead. In the workspace it uses `bash` for shell commands, Git and GitHub, and `read` for files or chat attachments. `space` creates new documents and manages existing files. In Telegram, `history` reads only the current group or topic.

## Connecting tools

Open **Settings → Connectors**. Choose **Apps** to add a listed service such as Gmail or GitHub, or **MCP servers** to add a server by address. Each tab remembers its own search while you switch between them.

For MCP, enter the server’s Streamable HTTP endpoint (usually `/mcp`). If a connection uses the older HTTP+SSE transport, switch it to the Streamable HTTP endpoint provided by the service.

Connected tools are available to every bot. Use the menu beside a connection to manage it or remove it.

## Peer coordination & live awareness

All bots (including **Dino**) are equal peers and coordinate through the shared **Tasks** queue and shared **Memory**:

- **Shared tasks (`tasks`):** Create scoped deliverables with `acceptance_criteria`, `depends_on`, and `resources` locks so idle teammates self-pick eligible work without conflicts — see [Tasks & Permissions](tasks.md).
- **Delegated permissions:** `main` holds all `<resource>:<action>` permissions by default and can delegate subsets (including `bots:grant`) to specialist bots such as a PM.
- **Shared memory:** All bots read and update the same shared knowledge base so context stays aligned without noisy bot-to-bot chats.

You can ask any bot to coordinate with teammates:

> Read the notes from this week's interviews. Draft a short brief, link each finding to its source, and ask the reviewer to flag anything the notes don't support. Save the draft for me to read.

In a bot's chat, the messages bots send each other between two replies show as one line in the header of the reply they led to, such as **Architect and Builder · 3 messages**. Select the line to see each message with its time and first line, and select a message to open the other bot's chat. Messages that no reply has followed yet show as one line of their own.

### How bots check their work

A bot tests a result before it says the work is done, in the way that fits the work:

- **Code and data:** it runs the tests, or writes a small script that works the result out another way.
- **An app or a web page:** it runs it and looks at pictures of it, at the size of a computer and of a phone. RushDino also tells the bot about script errors and about a page that runs past the edge of the screen. The bot opens it in a browser of its own, without your sign-ins. It needs a model that can see pictures, and bots on the Antigravity CLI can't see them yet.
- **A document, research or a change in another service:** it opens the saved file, the source or the service again.

A bot picks its own checks, so ask for one when it matters: "Test it with an empty list too."

### Git and GitHub commands

Bots run `git` and `gh` through Bash. The commands use the tools, files and credentials available in the bot’s shell. If a command needs a sign-in or permission, the bot can report the CLI error. To commit or push, ask the bot explicitly.

### GitHub connector sign-in

Bots can use GitHub tools through the GitHub connector in **Settings → Connectors** using the GitHub account signed in on the server's computer (or `RUSHDINO_GITHUB_TOKEN` when set). Choose **Sign in** on GitHub there, enter the one-time code on GitHub, and approve (or run `gh auth login`). Limit that account to the intended repositories and keep branch protection in place.

## Deleting a teammate

Deleting a peer teammate permanently removes its profile, private workspace, and one-on-one chat history (its Desktop direct chat and any paired Telegram DMs). Shared group chats, channels, and inter-bot message history are preserved. Main (**Dino**) cannot be deleted.

## Heartbeat & silent recovery

Main and eligible peer bots wake periodically through **Heartbeat** when SQLite shows pending work or backlog changes (zero model tokens when idle or unchanged during cooldown). Bots inspect their current work and backlog using their normal tools and stay silent unless something needs your attention. Orphaned crashed runs are cleared automatically by the crash watchdog. Configure Heartbeat scheduling and watchdog intervals in **Settings › Background**. See [Routines & Schedules](routines.md#heartbeat--crash-watchdog) for details.

## Parallel work on the Board

A bot can work on several tasks at once and keep chatting with you. It can also find specialists by role or skill. Each lookup returns up to five eligible teammates. A group search stays within that group.

If an open choice would change the plan, the bot can recommend an option and ask you before assigning work that depends on your answer.

Each assigned task runs on its own and delivers its result directly to the original conversation when it finishes, without replacing your bot’s reply with a Board placeholder. A quick exchange between bots stays in messages.

Each new assignment gets a title. If a bot omits it, the Board uses the first meaningful line of the request. Open a task to see its full result.
