---
title: "Web app"
description: "The operator's surface: how it is served and what it shows."
---

The web app is the primary surface. The macOS app follows it and shares the server's contracts.

<Info>**Status:** Built. Screen layouts are only partly ported to the design mock; see Web app in [tech debt](../tech-debt.md).</Info>

## Rules

### Tracing

- **One tree per unit of work.** Every user request, Main routing step, delegation, LLM call and tool call is a span in the local SQLite database, with tokens, latency, cost, error and truncated input and output.
- **Read in place.** Quality control, bottleneck detection, Metrics and self-improvement query this store directly; it is not an export. Metrics counts calls, tokens and estimated cost from spans, never from a separate end-of-turn ledger, and cost is an estimate, not an invoice.
- **Retention.** Detailed spans are kept for a bounded period; daily aggregates are kept indefinitely.
- **Latency diagnostics go to process logs,** without payloads, not to more database writes.
- **Structural failures are classified by rules.**

Why: self-improvement needs the parent/child structure across Main and teammates, held locally. An OpenTelemetry export as the primary store breaks local-first operation (it may come later as an optional exporter), and stitching separate tool and usage logs at read time has no tree.

### Hosting

- **One binary.** The server embeds the built web app and serves it on its own listener when the web app is enabled. It is off by default; init asks, or a flag decides.
- **The web listener is a gateway.** It admits a request only with an allowed `Host`, a matching `Origin` and same-origin fetch metadata, and a write only with a same-origin `Origin`. An API request also needs a browser session, which only a one-time launch link from `rushdino open` starts; each browser opens its own. Admitted requests run as the operator.
- **Tailscale is the only remote way in.** Enabling remote access requires a running Tailscale with a MagicDNS name and publishes through Tailscale Serve. The listener binds only loopback or Tailscale addresses, and Funnel requests are refused, so the app is never public. Tailnet ACLs decide who reaches it; a browser there still needs a launch link.
- **A development gateway applies the same rules.** Frontend development and a desktop-launched backend use a separate gateway with the same launch link, session and origin checks.
- **Paths, not hashes.** Navigation uses browser history paths, and both hosts serve the app shell for a workspace path on direct entry and refresh; missing assets and API routes keep their own responses.
- **Web first.** The macOS app follows the web app and shares its server contracts.

Why: a headless server has no JavaScript runtime to run a separate gateway, and a loopback-only gateway leaves a server reached over SSH or Tailscale without a UI. An SSH tunnel is rejected as the supported path because each operator would have to get forwarding and ports right.

### Workspace

- **Compact outer rail.** On desktop, the outermost rail keeps **Home** (Dino and all bots), **Brain**, **Board** (`/board`, the Kanban task board for managing and dispatching bot work), **Channels** (`/channels`, outside chats the bots meet on Telegram), and **Spaces** (`/spaces`, for installing, toggling, and uninstalling Space extensions) together at top with no divider between them (`⌘K` opens quick search across pages and bots), renders any enabled installed Spaces below a divider beneath **Spaces** (hiding the divider when none are enabled), and keeps **Settings** pinned at the bottom.
- **Home is a Bots workspace.** The Home sidebar pins **Dino** prominently at top (with a larger avatar and name only, plus an amber waiting-on-you dot when items wait), followed by peer bots stored in SQLite with their animated procedural avatar, live mood, needs-attention (`Waiting on your approval` amber dot, since amber marks only what needs the operator) / pending inbox indicators, and latest task or message preview. Creating bots (via the `+` button modal, with optional starter job blueprints across all 9 work categories while fresh homes remain Dino-only), opening the unified **Attention List** dialog (pending approvals, paused bots, blockers/review requests, failed routines, budget alerts) from the amber `Waiting on you` rows at the top of Dino's **Work** section (the Home header holds only Search and New bot, and Dino's sidebar row carries an amber `Waiting on you` dot while any item waits), switching between Dino (`/chat`) and peer bots (`/chat/:agentId`), and managing bots happen directly on Home without a separate `/agents` page; selecting a peer bot opens a direct conversation view backed by its inbox (`GET /api/team-activity?agent=<id>` and `POST /api/agents/:id/assign`), supporting inline pending approval/question cards (`QuestionForm`), live working indicator, history pagination, date separators, persistent per-bot draft isolation, and compact inter-bot handoff notes (bots coordinate handoffs themselves; the operator chats freely with any bot without a manual handoff control). Peer bots share the local workspace and connections; host Security levels and the OS write fence bound execution rather than per-bot oversight gates.
- **Right-hand Bot Info panel.** The right panel (300 px; the narrow-viewport sheet is the same width, capped to the screen) opens beside the conversation on desktop `/chat`; its round Close button hides it and the bot pill at the top of the conversation brings it back. It follows the active selection (`Dino` or a peer bot) and holds, in order: the bot's avatar and name (a peer bot adds its live mood, and a paused one a Resume control); **Work**, the bot's board tasks (Dino: the Attention List's waiting items first, then every bot's active tasks; a peer bot: its own tasks), active before recently done, five at a time with **Show more**, each opening the task on `/board`; **Suggested**, with **Create a routine** (the bot's recurring loops, with schedule presets, local/UTC timezone, editing and run history, in a dialog) which **Hide** folds away per browser; **Communication**, a clickable Telegram card showing the bot's live Telegram status (clicking the card opens the dialog to link a Telegram BotFather token and pair one private operator Telegram chat); and **Setup**, with borderless `Model` and reasoning `Effort` controls for that bot (plus a read-only Space notice for Space-owned bots), while bots self-manage their own working rules and seat notes via `memory` without an operator `Edit bot` action. In Developer mode only, a final `Developer` section shows Dino's `Context` and `Activity Monitor`. Connectors and Local CLIs live in Settings › General.
- **Kanban Task Board, Space Build, Daily Activity Log, Brain & Budget Settings.** `/board` provides a 5-column bot-managed Kanban board (`Backlog`, `In Progress`, `Review`, `Blocked`, `Done`) backed by `bot_tasks` (`/api/tasks`), where Dino and peer bots create, claim, move, dispatch, and close tasks themselves in-process via the `team_tasks` tool, while the operator monitors the board read-only (one compact filter bar with search plus multi-select dropdowns for bots `Unassigned`, `Dino`, or peer bots and priorities, opening any card to inspect live details, with no manual create, move, dispatch, edit, or delete controls and with internal task/session IDs hidden). Completion syncs back to `done` and failure syncs to `blocked`. `/spaces` shows Spaces as tiles in two sections: **Your Spaces** (installed, with version, Enabled/Off and table status, any error, Enable/Disable, one Open link per screen, and Uninstall once the Space is turned off) and **Available Spaces** (catalogue entries from `/api/spaces/catalog` not yet installed, each with Install); an **Install from package** button reveals the package-source field, where Enter installs, and `?space=<id>` marks that Space's tile. When the **Build** Space is installed and enabled, `/spaces/build` (and `/spaces/build/:sessionId`) provides a 3-column session-driven software workspace: left sidebar whose top row shows how many sessions wait on the operator (**Need You**, status Waiting on you) and how many the team is working on (**Running**: analyzing, planning, building or reviewing), then three icon buttons: **New thread** (`+`, the sidebar's only `+`: opens the **new session** screen in the center: a card listing the recent projects (folder icon and name, most recently updated first, at most eight, the open project selected), a **This computer** environment line (sessions run on this machine) and **Choose a folder to work in**, which opens the New project dialog; below it the composer, *Describe a task or ask a question*, with a project chip that switches the project the same way; picking a project never opens one of its sessions, and the first prompt creates the session in the picked project, titled from the prompt), **Search** (magnifier: opens a search field below the row that filters projects and sessions by name, over what the page has loaded; it does not search chat contents; Escape or its close button clears it) and **View** (filter: a menu choosing **Projects** or **Latest**); below them **Pinned** (the projects and sessions the operator pinned, oldest pin first, from each row's pin button; pins are stored on the server) and **Projects** as one tree: a folder per project, the open project (the one of the session shown) expanded to its sessions, each a title with a status dot (none while idle), the other projects collapsed until opened—clicking a project folder expands or collapses its threads without changing the open thread or URL—and sessions whose project was removed under **No project** at the end; the **View** menu switches that list between the project tree (the default) and **Latest**, every session across projects newest first (by last update), each a title with its status dot and project name; the choice lasts while the page is open; Pinned and Search work in both, and in Latest, Search keeps the sessions whose title or project name matches; the **New project** dialog (opened from **Choose a folder to work in**) names the project and browses/selects a local folder from the machine (or switches to GitHub URL to clone into a folder), and the new project becomes the picked one; a new session gets its own git worktree on a `build/<slug>` branch when the folder is the top level of a git repository with its own `.git`, never in a repository the folder merely sits inside; when a removed session had worked in the folder itself, the page asks the operator to check the repository's `.git/config`, `.git/hooks` and `.git/info/attributes` and starts the session once they confirm, the open session's **thread** in the center, and the **session panel** on the right; see [Workspace tabs](spaces.md#workspace-tabs). The thread holds the session's chat with Dino and the team's work as outcomes (Work items, the team's posts and the Result; see [The thread](spaces.md#the-thread)), auto-scrolling to the latest message via `MessageScroller` with a floating jump-to-latest button, above the clean build composer, where every prompt goes to Main, which splits the work across the team, tracks `build:<session_id>` board cards, reviews and reports back with proof, under a header with the session title, its status and the project, branch and folder. The session panel's tabs are **Overview** (the Session Inspector: the session title with its project, bot count and start time; **Pull request** with the branch → base, the PR's state, mergeability and a GitHub link; **Checks** with each check's result, duration and logs link; **Reviews** with each reviewer's latest verdict; **Changes** with each changed file's added and removed lines, all read from the project's git and `gh` (`GET /api/spaces/build/sessions/:id/git`) with an empty state when there is no branch, GitHub remote, `gh` or pull request, and Checks and Reviews only with a pull request; **Worktree** with the session's worktree folder and the size it takes on disk (`GET /api/spaces/build/sessions/:id/disk`), for a session that has one; then **Session Tasks** synced with `/board`, the **Project** name and folder, and the starter Build team bootstrap), **Changes**, **Files** and **Processes**, then a tab per Office page linked in the feed. The session panel shows only while a session is open: the new session screen (from **New thread**) has no panel and no button to bring it back. Its left edge drags to resize it, a button in its strip hides it and one in the session header brings it back; below 1024 px the sessions sidebar and the session panel open as left and right sheets from buttons in the session header. When the **Office** Space is installed and enabled, `/spaces/office` (and `/spaces/office/:pageId`) shows a page tree, a block editor and a panel for asking Main about the open page; see [Office](office.md). `/team-activity` provides a dedicated daily log view filterable by calendar `date`, message `kind`, and agent. `/brain` has three tabs: **Memory**, **Knowledge** (planned) and **Skills**; see [Memory](memory.md#guidance). Memory lists Memory records and Pinned instructions (`/api/pinned-instructions`) together, with a changelog of what the bots added, edited and deleted (including dream changes from `/api/dreams`) and an Undo on each undoable change; the bots manage its contents themselves. It filters by kind, by scope (**General** or a project, planned) and by who learned each item (**Learned by**: Dreamer, Main), sorts by **Most used**, lists each item's source, who learned it and how often it was used, and keeps retired items behind a **Retired** chip. Knowledge lists the files and folders the operator added, general or per project, with each one's index state; it is the one tab where the operator adds and removes things. Settings › General includes a read-only **Connectors** list (`GET /api/mcp/status`: each MCP connector's state and tool count) and a read-only **Coding Agent CLIs** checklist (`GET /api/system/capabilities` with on-demand re-check) showing which coding agent CLI tools (`codex`, `claude`, `agy`, `opencode`) are installed and ready on `PATH` with their tool icons, alongside optional daily/weekly USD spend caps and the extra on-demand usage switch (`limits.daily_budget_usd`, `limits.weekly_budget_usd`, `limits.allow_over_budget`).
- **Guided auth and provider-free reads.** Missing browser sessions (`401 No browser session`) show a guided launch-link card with the `rushdino open` command rather than a generic connection failure. Read-only Home, Spaces, Team Activity, and Loops views remain browsable before an LLM provider is connected.
- **A reply is Markdown.**
- **Main speaks in bubbles.** Each `send_user` message is its own bubble, shown while the run continues; completion changes the working indicator, not the delivered bubbles. Progress messages are stored apart from model messages, so they cannot split an assistant and tool-result group, and an identical final copy of a sent message is not another bubble. Reset clears them. `send_user` takes text only and reaches the conversation of its own run; delegates and background agents do not hold it. The loop rules are in [Harness](tools-and-commands.md#harness).
- **The operator steers a run by sending a message** while it continues. Cancelling a run is an API action, not a chat control.
- **Work status stays compact.** Chat shows that work is in progress; with Developer mode on, it opens the trace on demand.
- **A sent message is never silently lost or duplicated.** The outgoing bubble stays until the conversation holds its persisted counterpart. A failed send keeps its text and selected skills across navigation and reload until it is persisted or the operator dismisses it, and an uncertain send needs explicit confirmation before it is sent again.
- **Bot model and effort live in the right-hand card.** Chat composes messages without an inline model picker; each bot's model (Auto or explicit provider + model) and reasoning effort are saved on the bot itself in the right-hand panel and apply to the next turn. The model popup loads the model list only for the connection being browsed, and only while it is open. Settings owns connection credentials and testing.
- **Prompt edits take effect on the next turn.** Changes to bot instructions, skills, or pinned rules apply on the next turn without disrupting active transcripts or drafts.
- **The context view shows what was sent.** When Developer mode is on, the Context panel shows the share of the context window used, Compact session, the token breakdown, and the sent request, which reads the request recorded for the latest successful primary call, not reconstructed history. Snapshots are redacted before they are stored, bounded with explicit truncation markers, hold no media, are read on demand through an operator-only route and are deleted with their trace.
- **A measurement that is missing is shown as unavailable,** never as zero or empty: cache hit rate, context occupancy and quota alike.
- **Connection state is recorded, not probed.** A saved key alone is unverified and editing it clears the previous check. The quota rail shows only subscription providers whose recorded check succeeded and reads that state without calling the provider.

Why: a conversation needs useful updates without turning every internal step into another message, and the operator must be able to trust what the screen claims: that a message was sent once, which model answers, what the model was given and whether a number was measured.

### Developer mode

- **Off by default.** A new browser starts with Developer mode off, so the app shows only what the operator needs to work with the team.
- **A per-browser setting.** The toggle lives in Settings › General and is stored in that browser, like the theme. It changes no server configuration, and the server records traces, spans and context snapshots either way.
- **What it hides when off:**
  - the trace button on each message, and with it the trace browser;
  - the Context view (context share, Compact session, token breakdown, and the sent request);
  - the Context and Activity Monitor in the bot panel's Developer section;
  - every Metrics tab except Overview; a link to a hidden tab opens Overview;
  - Log level under Settings › Runtime and the Runtime home row under Local server.
- **What stays in both modes:** the bot panel's Work, Suggested and Setup, connectors, the bot model and effort controls, quota, the Home bots workspace and Brain screen, and the macOS menu bar.
- **Display only.** Hiding a tool never changes what is recorded, measured or enforced, and a hidden setting keeps its saved value.

Why: most of the time the operator talks to the team and does not need span trees, token breakdowns or host load; those tools stay one switch away for debugging and tuning.

### Dictation

- **Dictation is part of the core**. The web composer uses the server's dictation service through the authenticated browser session; no backend credential reaches browser code.
- **The draft is the operator's.** Transcription is inserted into the draft the operator reviews and sends; stopping finalizes the current phrase before the message can be sent. A failed session releases the microphone, keeps the draft and shows the service's error so the operator can retry.
- **Its own audio WebSocket,** admitted by the same origin and session checks as the API, on both web hosts.
- **Requirements.** The service is available when its macOS, Codex CLI and connected OpenAI requirements are met.

Why: an operator can dictate into the same draft they review and send, without exposing backend credentials to the browser.

### Telegram

- **Per-bot Telegram Bot API connection.** Each bot (`Dino` or a peer bot) connects its own Telegram account, a BotFather token, through operator-only routes (`GET`/`PUT`/`DELETE /api/agents/:id/telegram`, `POST /api/agents/:id/telegram/pair`).
- **Secrets stay in `credentials.toml`.** Bot tokens live under `[telegram_bot_tokens]` in owner-only `credentials.toml`, never in `config.toml` or SQLite, are masked as `***` on `/api/credentials`, and are registered for trace/log redaction. Deleting a peer bot stops its poller and removes its token.
- **The operator's DM is paired once.** Connecting validates the token with Telegram's `getMe` API and issues a one-time 6-character pairing code valid for 10 minutes. Only a private DM (`chat.type == "private"`, non-bot sender) sending `/pair <CODE>` or `/start <CODE>` binds `allowed_chat_id`.
- **An upgrade keeps the old Telegram setup.** A v0.1.3 install, which had one Telegram bot for Main, keeps its token and its paired private chat as Main's connection, and its old private Telegram chats as archived history; old group chats are removed; see [Schema](../schema.md).
- **Two-way routing in the DM.** Messages from the paired private chat run through the bot's normal execution path (Main on `desktop`, peer bots through inbox assignment) with safety filtering and return replies to Telegram chunked at 4000 characters.
- **Every other chat is a channel.** Groups, topics and other people's DMs become [Channels](channels.md), held as `pending` until reviewed.

Why: per-bot tokens and one-time DM pairing let the operator talk to Dino or any teammate from Telegram without exposing local authority to strangers or leaking tokens into SQLite or logs.

### Channels

- **Review outside chats.** The Channels page (`/channels`, in the outer rail) lists every channel with its platform, kind, state, seats and recent messages. The operator sets a channel `active`, `paused` or `blocked`, picks its lead and seat roles, writes notes the bots see in the channel card, and sets a participant's role, through operator-only routes (`GET /api/channels`, `GET`/`PATCH /api/channels/:id`, `PUT /api/channels/:id/seats/:bot`, `GET /api/channels/:id/messages`, `PUT /api/channel-participants/:platform/:user`).
- **Pending chats ask for attention.** A `pending` channel is an Attention List item until it is reviewed.
- **Privacy mode hint.** A group channel reminds the operator that a Telegram bot sees every message only with privacy mode off or as an admin.

Why: the operator decides which outside chats the team works in, and sees what the bots said there, from the office.

### Avatars

- **Procedural bot faces & live moods.** Each peer bot keeps an explicit or deterministic procedural avatar (`8` shapes × `16` distinct two-eye expressions × `12` colours stored in `bots.avatar_json` and customizable in Bot Editor's visual Avatar Studio with thumbnail grids, Randomize, and Reset), animated by live working mood (`idle` eye-blink, `thinking` dots, `collaborating` orbit ring, `waiting_approval` amber notification dot, `blocked` alert, a brief `done` check or `failed` cross, and the activity marks below). Fallback text initials follow the uppercase display-name initial rule. Personality and role routing do not depend on the avatar.
- **A face from the id rests calm.** A bot with no stored choice takes its shape and colour from a hash of its id, and its expression from the six calm ones (`neutral`, `attentive`, `happy`, `curious`, `proud`, `shy`); the other ten are picked, never assigned.
- **One body, lit by size.** Each shape is one plain outline in one colour with the eyes as its only marks. From 21 px up it is lit evenly from the top left, a light tint into the colour into its shade; at 20 px and below it is a flat fill.
- **Motion that reads as alive, and only where it can be seen.** An idle bot breathes and blinks irregularly; `thinking` adds a glance side to side, `waiting_approval` a held head tilt, `blocked` one shiver that settles into a slump, and `done` one hop that lands before the check appears.
- **The face acts out what the bot is doing.** While a run works, the face follows its `activity`: `reading` scans its eyes left to right, `writing` nods quickly as if typing, `running` bounces with a spinning gear mark, `talking` shows the orbit ring of `collaborating`, and `thinking` keeps the glance and dots. Blocked and waiting for approval win over any activity.
- **A result shows for 5 seconds, then the face rests.** When a bot's `last_outcome` changes, the face plays it once: `success` hops and shows the check, `failed` droops and shows a red cross. If no new state follows within 5 seconds, it returns to its resting face; an outcome older than a minute when the screen first sees it is not replayed. Loops start at a phase taken from the id, so a list never blinks in sync. Every size moves, down to the 16 px chips; below 36 px the orbit ring is thinner and sits closer. Reduce Motion stops all of it.
- **Every avatar shows the bot's live state.** Wherever a bot's face appears (sidebars, chat notes, Build, Board, Office, team activity), it shows that bot's current mood, pending approvals and recent completion from the agents list, refreshed every few seconds; a screen that already holds those values passes them in.
- **Main is a bot like the rest.** Main has no stored choice and always shows `circle` · `happy` · `blue`, everywhere the web app shows it, with the same moods and motion. The branded Dino mascot stays out of the web app; its assets are kept for the macOS app and a later rebrand.

Why: procedural SVG avatars give each bot a distinct, deterministic visual identity with zero external assets or network fetches, and uppercase initials provide a reliable fallback. A calm resting face keeps a roster from looking angry or scared for no reason; flat fills keep 16–20 px chips legible in dense lists, and motion at every size lets the operator see at a glance which bot is working, waiting or stuck wherever it appears; one-off entry motions say what changed without looping for the minutes a state can last.

### Menu bar

- **Status from existing contracts.** The menu under the menu-bar Dino shows whether the server is running, the agent count with how many are auto-paused, whether Main is working, active Background work, questions waiting for the operator, and the last 24 hours of tokens and estimated cost from Metrics. It adds no server route; usage refreshes every minute and the rest follows the app's own polls.
- **A status line opens its screen.** Agents, Background work, waiting questions and usage open the Agents screen, the Background work panel, Main chat and Settings › Metrics.
- **Shortcuts work while the menu is open:** ⌘O open RushDino, ⌘N new chat, ⌘K search, ⌘B Background work, ⌘, Settings, ⌘Q quit. There is no system-wide hotkey.

Why: the operator can check on the team and jump to a screen without bringing the window forward first.

Related: [Display feed](chat.md#display-feed).

## Code

| Path | Holds |
| --- | --- |
| `web/src` | The web app |
| `web/src/features` | One folder per screen |
| `web/src/lib` | Shared client utilities (`attentionApi.ts`, `conversationEvents.ts`, `developerMode.ts`, `dinoStatus.ts`) |
| `web/src/components/ui` | The shared design-system components |
| `web/src/components/conversation`, `web/src/components/attention`, `web/src/components/spaces` | Shared conversation, attention, and Space UI components |
| `crates/server/src/web_host.rs` | The embedded web host and its gateway rules |
| `crates/cli/src/tailscale.rs` | Tailscale Serve setup |
| `crates/server/src/routes/browser_sessions.rs` | Launch links and browser sessions |
| `crates/agent/src/tracing` | The span store and its queries |
| `crates/server/src/routes/traces.rs` | Trace routes |
| `crates/server/src/metrics_service/` | Metrics queries, comparison, prompt-cache, and subscription analysis |
| `crates/server/src/routes/metrics.rs` | Metrics routes |
| `crates/server/src/routes/dictation.rs` | The dictation WebSocket |
| `crates/server/src/telegram/` | Per-bot Telegram polling, pairing, and message routing |
| `crates/server/src/routes/telegram.rs` | Per-bot Telegram connection routes |
| `crates/server/src/routes/channels.rs` | Channel review routes |
| `web/src/features/channels` | The Channels page |
| `macos` | The macOS app |
| `macos/Sources/RushDinoMac/Views/MenuBarContent.swift` | The macOS menu-bar menu |

Colour, type, components and motion are specified in [Design](../design.md).
