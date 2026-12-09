---
title: "Desktop app"
description: "The operator's surface: how it starts and what it shows."
---

The GPUI desktop app is the only operator surface. It launches its own local server and calls the server's routes; the `rushdino` CLI ships the server alone. The desktop app is released for macOS and Windows; Linux runs the server headless.

<Info>**Status:** Built: Home, Board, Brain, Channels, Spaces (folders of files, one window per file), Settings with Metrics, and Developer mode. Gaps are listed under Desktop app in [tech debt](../tech-debt.md).</Info>

## Rules

### Tracing

- **One tree per unit of work.** Every user request, Main routing step, delegation, LLM call and tool call is a span in the local SQLite database, with tokens, latency, cost, error and truncated input and output.
- **Read in place.** Quality control, bottleneck detection, Metrics and self-improvement query this store directly; it is not an export. Metrics counts calls, tokens and estimated cost from spans, never from a separate end-of-turn ledger, and cost is an estimate, not an invoice.
- **Retention.** Detailed spans are kept for a bounded period; daily aggregates are kept indefinitely.
- **Latency diagnostics go to process logs,** without payloads, not to more database writes.
- **Structural failures are classified by rules.**

Why: self-improvement needs the parent/child structure across Main and teammates, held locally. An OpenTelemetry export as the primary store breaks local-first operation (it may come later as an optional exporter), and stitching separate tool and usage logs at read time has no tree.

### Launch

- **The app starts its own server.** It runs the `rushdino` binary bundled in the app (or the one `RUSHDINO_SERVER_BIN` names, else one beside the app or on `PATH`) on a free loopback port, waits for it to be healthy, and stops it when the app exits. A server it did not start can be named instead, for development.
- **Every request is signed.** The app signs each API request with the server's API secret (Operator HMAC). There is no other operator credential and no second browser listener; remote servers are reached only over private Tailscale Serve using saved server profiles and OS keychain credentials.
- **Provider sign-in leaves the app only for the provider's page.** OpenAI sign-in returns to a local callback the server listens on while a sign-in waits, else the operator pastes the redirect; Anthropic shows a code to paste; OpenRouter's callback is caught by the app's own local listener. See [Models](models.md).
- **Standard menus.** On macOS the app, File, Edit, View and Window menus carry the standard shortcuts (⌘, Settings, ⌘N new conversation, ⌘\ toggle sidebar, ⌘W, ⌘M, ⌘H, ⌘Q); every shortcut is reachable from a menu item.

Why: one native app that owns its server is the simplest way in for a single operator on one machine; a second, browser-based surface needed its own gateway, credentials and remote-access rules for little gain.

### Workspace

- **Compact outer rail.** The rail keeps **Home** (Dino and all bots), **Brain**, **Board**, **Channels** and **Spaces** together at the top, and keeps the per-provider quota rings and **Settings**, with a server status dot, pinned at the bottom. Hovering a quota ring opens a small card beside it, pointing at the ring and sized to its content: the provider mark and plan name, then each quota window's remaining share with a bar and when it resets. Windows the provider splits by model family sit under one family heading.
- **Home is a Bots workspace.** The bot list grows from 288 to 352 px with the window. It pins **Dino** at the top with an 84 px avatar box, 1.5 times the side length of a peer’s 56 px box, followed by the peer bots with their live avatar, mood, waiting-on-you and inbox indicators and latest task or message preview; Search and New bot sit in its header. Selecting Dino or a peer bot opens a direct conversation with it, with inline question and form cards, a live working indicator, history paging and a draft kept per bot. Bots coordinate handoffs themselves; the operator chats freely with any bot. Peer bots run freely inside the harness while the runtime server guards sensitive files, retrieved data, and mission folders.
- **Right-hand Bot Info panel.** The bot pill centred over the conversation (avatar and name) shows and hides the panel; while the panel is hidden, hovering the pill reveals a › chevron. The panel grows from 340 to 400 px with the window. It follows the selected bot and holds, in order: a 112 px avatar (twice the size of a peer avatar in the left sidebar) and name (a peer bot adds its mood, and a paused one a Resume control); **Work**, the bot's board tasks (Dino: the items waiting on the operator first, then every bot's active tasks), active before recently done, five at a time with **Show more**, where a task opens its Board drawer and a waiting item opens the Board; **Suggested**, with **Create a routine**, which can be hidden; **Communication**, the bot's Telegram card; and **Setup**, the bot's Model, whose picker also sets reasoning effort. Bots manage their own working rules and seat notes through memory; there is no Edit bot action. In Developer mode a final **Developer** section shows Dino's Context and Activity Monitor.
- **Routines.** **Create a routine** opens the bot's routines in a dialog: each can run now, be edited, enabled or disabled, show its recent runs, and be deleted after a second confirm; the form takes a name, model tier, cadence preset (or a custom interval or cron expression), `local` or `UTC` timezone, prompt and *Stay quiet if nothing new*, and is checked before it is sent.
- **One chat box.** Bot chats and file windows share one chat box. Each bot has its own chat, so the box has no bot picker. It is a one-line pill (+, text, a round button) and becomes a rectangle with its actions on a row below at two or more lines or with attachments. + or dropping files attaches them. Typing @ opens a picker right above the box that tags a Space, folder or file (→ walks into a folder); a tag deletes as one piece and is sent as a link to that file. The round button is a mic for dictation while the box is empty, a send arrow that pops in once there is text, and Stop while a file's team works and the box is empty.
- **Board is read-only.** The Board shows the bot-managed task board in five columns (`To do`, `In progress`, `Review`, `Blocked`, `Done`) beside a sidebar of views: **All tasks**, then one per bot under **Bots**, each with its task count once the board has loaded. One view is chosen at a time and **Filter tasks** narrows it by text. A card shows its title and its bot (or *Unassigned*), and on the right its completion time once done (the time today, otherwise the day), else the pull request number its expected proof links (on GitHub, GitLab or Bitbucket; any other link shows in full in the drawer). The task drawer, headed by its column, shows the status, title, assignee, author, priority, linked pull request (or the expected proof) and description; it follows the live task and closes when it goes away. Dino and peer bots create, claim, move, dispatch and close tasks themselves; the operator has no create, move, dispatch, edit or delete control and never sees task IDs. Completion syncs a task to `done` and failure to `blocked`. The views, cards and drawer work from the keyboard; a filtered empty column says *No matching tasks*.
- **Page sidebars collapse.** ⌘\ (View › Toggle Sidebar) or the sidebar button beside the traffic lights hides and shows the sidebar on Board, Brain and Spaces. While it is hidden, a small notch at the work area's top left keeps **Show sidebar** and **Search**, and the header names the chosen view. Spaces starts with the sidebar hidden. Each page keeps its choice until the app quits.
- **Brain.** Brain has three tabs, **Memory**, **Knowledge** and **Skills**; see [Memory](memory.md#guidance). The bots manage Memory themselves; Knowledge is the one tab where the operator adds and removes things.
- **Spaces.** Opening Spaces shows the operator’s Spaces, their file counts or availability, and up to six recently modified files across them. Files open directly from the overview. **Search spaces and files** matches words across filenames, paths, Space names, and the last recorded editor. It searches the file lists already loaded and prioritizes filename matches. The search button focuses the field from either view. **New Space** takes a name and opens its empty root. **Link existing folder** adds an existing directory alongside managed Spaces. Opening a Space shows its immediate folders as tiles with sample child names, followed by its files in name order. Open a tile to browse that folder, or pick an ancestor in the breadcrumb to go back. The plus menu creates a named file, folder or template at the current level. **Add files** and a drop on the background import into that level. Dropping on a folder tile imports into that folder. The file-type menu includes matching files in subfolders and shows their locations. Saved Results and bots working in the Space appear below the root listing when present. **All spaces** returns to the overview. The sidebar switches Spaces, offers Show in Finder for linked folders, and can remove a Space. The selected Space’s tree, Results and presence refresh on a short poll.
- **One window per file.** Opening a canvas, song, doc, code or text file opens it in its own OS window (opening it again brings that window forward); images, PDFs, audio and other files open in the system's app. The window shows the Space and file name, the file kind, the bots in the file and **Open in Finder**, the editor for the kind, and on the right the file's **Team** chat: the operator sends a prompt and Dino brings in the bots, whose posts to each other show in the thread. What the operator picks in the editor (a frame, a layer, a lyric line) goes with the message. While the team works, the chat box names who is editing and offers Stop.
  - **Canvas**: pages and the picked frame's layers on the left, the page's frames drawn from their SVG or HTML on the board, a zoom chip. Bots draw; the operator selects.
  - **Bot cursors on the canvas**: each bot working in the canvas's chat has a cursor in its color with its avatar and a tag saying what it does ("Editing Hero", "Typing in “Get started”", "Talking to Pixel", "Thinking"). The cursor rests where the bot's last call on this canvas worked: on the layer its last edit changed (found by comparing the frame before and after), else inside that frame, else along the top of the board; a frame being changed gets a thin outline in the bot's color. It glides to a new spot, shows "Done" when the bot stops, then fades. A changed frame keeps its old drawing until the new one is drawn. The window asks for cursors every 0.7 s.
  - **Song** (`.song`, RushDino's own JSON format): duration, tempo, key and meter, the sections over the tracks, and Lyrics (with chords), Piano roll and Mixer tabs. Muting a track writes the file back; keys the app does not know are kept.
  - **Doc, code and text**: the text in an editor, saved with ⌘S or Save; a save that finds the file changed on disk asks before overwriting.
- **Outside links are http and https only.** A link in a reply or a paper opens outside the app only for `http` and `https`; a page link opens the page in the app.
- **Settings.** **General** (Local server, the read-only Connectors list, Coding agent CLIs, Appearance and the Developer mode switch), **Providers**, and **Metrics**. Settings shows only what the server returned and keeps the previous value when a save fails. Optional daily and weekly spend caps and the over-budget switch live in General › Limits too.
- **Metrics.** The Overview (range 24h, 7d or 30d, and Refresh; summary figures, token and latency charts, tokens by model, run and log counts) and, with Developer mode on, **Tools**, **Cache**, **Breakdown**, **Compare** and **Bottlenecks**, each loaded only when shown. A new range or refresh keeps the shown figures until its answer lands, and only the latest read is applied.
- **Usable before a provider is connected.** Read-only screens stay browsable before an LLM provider is connected.
- **A reply is Markdown.**
- **Main speaks in bubbles.** Each `send_user` message is its own bubble, shown while the run continues; completion changes the working indicator, not the delivered bubbles. Progress messages are stored apart from model messages, so they cannot split an assistant and tool-result group, and an identical final copy of a sent message is not another bubble. Reset clears them. `send_user` takes text only and reaches the conversation of its own run; delegates and background agents do not hold it. The loop rules are in [Harness](tools-and-commands.md#harness).
- **The operator steers a run by sending a message** while it continues. Cancelling a run is an API action, not a chat control.
- **Work status stays compact.** Chat shows that work is in progress; with Developer mode on, it opens the trace on demand.
- **A sent message is never silently lost or duplicated.** The outgoing bubble stays until the conversation holds its persisted counterpart; a failed send keeps its text, and an uncertain send needs explicit confirmation before it is sent again.
- **Bot model and effort live in the right-hand panel.** Chat composes messages without an inline model picker; each bot's model (provider + model; no Auto) and reasoning effort are saved on the bot and apply to the next turn. The model picker also sets the reasoning effort for the chosen model: Low, Medium or High, limited to those the model offers and hidden when it offers none. A bot with no saved effort runs at Medium (the harness default) and the picker shows Medium; there is no separate Effort row. The model list loads only for the connection being browsed, and only while the picker is open; a model its catalog marks free (no per-token cost, such as OpenCode's free models) carries a small green **Free** tag. Settings owns connection credentials and testing.
- **Prompt edits take effect on the next turn.** Changes to bot instructions, skills, or pinned rules apply on the next turn without disrupting active transcripts or drafts.
- **The context view shows what was sent.** With Developer mode on, the Context view shows the share of the context window used, Compact session, the token breakdown, and the sent request, read from the request recorded for the latest successful primary call, not reconstructed history. Snapshots are redacted before they are stored, bounded with explicit truncation markers, hold no media, are read on demand through an operator-only route and are deleted with their trace.
- **A measurement that is missing is shown as unavailable,** never as zero or empty: cache hit rate, context occupancy, quota and Metrics figures alike.
- **Connection state is recorded, not probed.** A saved key alone is unverified and editing it clears the previous check. The quota rings show only subscription providers whose recorded check succeeded and read that state without calling the provider. When a connected subscription reports credits, the quota tooltip and Settings usage view show them alongside the quota windows; when the weekly quota reaches 0% while credits remain, the ring switches to the amber credit indicator labelled `Using credits` until the quota resets or credits run out.

Why: a conversation needs useful updates without turning every internal step into another message, and the operator must be able to trust what the screen claims: that a message was sent once, which model answers, what the model was given and whether a number was measured. The Board's views narrow it to one bot in a click, and a hidden sidebar gives the columns the window.

### Developer mode

- **Off by default.** A new install starts with Developer mode off, so the app shows only what the operator needs to work with the team.
- **An app setting.** The switch lives in Settings › General and is kept by the desktop app, like its theme. It changes no server configuration, and the server records traces, spans and context snapshots either way.
- **What it hides when off:**
  - the trace button on each message, and with it the trace browser;
  - the Context view (context share, Compact session, token breakdown, and the sent request);
  - the Context and Activity Monitor in the bot panel's Developer section;
  - every Metrics tab except Overview; turning it off while on one of them shows Overview;
  - the read-only Configuration in Settings › General.
- **What stays in both modes:** the bot panel's Work, Suggested and Setup, connectors, the bot model and effort controls, quota, the Home bots workspace and Brain.
- **Display only.** Hiding a tool never changes what is recorded, measured or enforced, and a hidden setting keeps its saved value.

Why: most of the time the operator talks to the team and does not need span trees, token breakdowns or host load; those tools stay one switch away for debugging and tuning.

### Dictation

- **The service lives on the server.** Dictation is a server service behind an operator-only route; no backend credential reaches the app. The chat box includes a microphone control that checks server availability and streams speech into the active draft over the signed operator WebSocket (macOS; unsupported hosts report unavailability cleanly).
- **The draft is the operator's.** Transcription is inserted into the draft the operator reviews and sends; stopping finalizes the current phrase before the message can be sent. A failed session releases the microphone, keeps the draft and shows the service's error so the operator can retry.
- **Requirements.** The service is available when its macOS, Codex CLI and connected OpenAI requirements are met.

Why: an operator can dictate into the same draft they review and send, without exposing backend credentials to the client.

### Telegram

- **Per-bot Telegram Bot API connection.** Each bot (`Dino` or a peer bot) connects from its Communication card using a BotFather token and operator-only routes. The dialog shows the token field during setup or replacement. It masks the token by default and clears it on acceptance, cancellation, or close. During pairing, icon buttons beside the `/pair` command generate a new code or copy the command. Tooltips name each icon. **Open chat** opens the bot’s private chat. Once connected, the key icon beside **Bot** opens token replacement, and the link icon beside **Private chat** starts pairing again. The unplug icon beside **Open chat** asks for confirmation before removing the saved token.
- **Secrets stay in `credentials.toml`.** Bot tokens live in owner-only `credentials.toml`, never in `config.toml` or SQLite, are masked on the credentials route, and are registered for trace/log redaction. Deleting a peer bot stops its poller and removes its token.
- **The operator's DM is paired once.** Connecting validates the token with Telegram and issues a one-time 6-character pairing code valid for 10 minutes. Only a private DM from a non-bot sender sending `/pair <CODE>` or `/start <CODE>` binds the allowed chat.
- **An upgrade keeps the old Telegram setup.** A v0.1.3 install, which had one Telegram bot for Main, keeps its token and its paired private chat as Main's connection, and its old private Telegram chats as archived history; old group chats are removed.
- **Two-way routing in the DM.** The paired private chat keeps a transcript separate from Home. Main answers in that conversation, and a peer answers on its own inbox lane for the DM. Both return replies to Telegram in chunks of up to 4000 characters. When the operator switches between Home and Telegram, the bot sees recent exchanges from the other channel and can search older messages.
- **Every other chat is a channel.** When the paired operator adds a bot to a Telegram group, it appears as `active` in [Channels](channels.md). New topics inherit the group state. Groups discovered without an operator invitation and other people's DMs start `pending`.

Why: per-bot tokens and one-time DM pairing let the operator talk to Dino or any teammate from Telegram without exposing local authority to strangers or leaking tokens into SQLite or logs.

### Channels

- **Review outside chats, not transcripts.** The Channels page lists every channel with its kind, title and state, and one line under it: how many messages wait in a pending chat, else the lead's headline, else the platform. The chosen channel shows what it is about (the lead's summary), what the bots did there, and what it started (board tasks, and what needs the operator first); a task opens in its Board drawer, and what needs the operator opens where the Attention List sends it. Beside it are the seated bots and the people who wrote there, each with their role, what the bots can use there ([Channels](channels.md#channel-turns)), and the notes for the bots (at most 4000 characters). The page never shows an active chat's transcript ([Channels](channels.md#review)).
- **Judge a pending chat by what it sent.** A `pending` channel shows its held messages so the operator can decide before activating it, and is an Attention List item until it is reviewed.
- **The operator sets the state, the notes and the tools; roles are read-only.** The page sets a channel `active`, `paused` or `blocked` (Blocked asks first), saves the notes, and turns **Full tools** on or off (on asks first, because people in the chat could then get the bots to run commands and change files), through operator-only routes. Seat and people roles are changed by asking Dino ([Channels](channels.md#channels)).
- **Outside text stays plain.** Headlines, summaries, names, task titles and held messages are shown as plain text, never rendered as markup.
- **Narrow windows stack.** When the window is too narrow for three columns, the bots, people, tools and notes move under the chosen channel in one scroll.

Why: the operator decides which outside chats the team works in and manages the team, not the conversation: what a chat is about, what the bots did and what waits on the operator answer that faster than a transcript.

### Avatars

- **Procedural bot faces & live moods.** Each peer bot keeps an explicit or deterministic procedural avatar (`8` shapes × `16` two-eye expressions × `12` colours, stored on the bot), animated by live working mood (`idle` blink, `thinking` dots, `collaborating` orbit ring, a solid amber circle with a cutout question mark when waiting for the operator, a solid red triangle with a cutout exclamation mark when blocked, a brief `done` check or `failed` cross, and the activity marks below). Fallback text initials follow the uppercase display-name initial rule. Personality and role routing do not depend on the avatar.
- **Sidebar and chat avatar transitions.** A change of face, thinking dots or status icon eases over 150 ms. The outgoing and incoming expressions share the bot’s moving silhouette. The question and alert symbols fade both in and out. If the state changes mid-fade, the next transition starts from the current pose and opacity. Newly mounted avatars and Reduce Motion show the current state immediately. The eyes move independently of the head. They scan successive lines during research, shift between fixation points during work, look up while waiting and down when blocked. Triangle and droplet bots use a wider horizontal glance with their narrow working eyes. In the sidebar, eyes ease into and out of each fixation while the body follows. The body carries its weight through intermediate poses before reversing direction. Working bots lean farther and dip as they turn. When switching between rest and work, the body settles over 260 ms while the expression fades over 150 ms. The eyes and silhouette share a subpixel transform so the movement stays smooth at sidebar size. Idle and completed bots look around between blinks. Each bot has its own timing, and hovering brings its gaze toward the operator. Reduce Motion keeps the gaze still and the eyes open.
- **Renaming the main bot.** Hover its name in the roster, chat header or Bot Info panel and select the pencil. Enter saves the new display name and Escape cancels. Conversations and assignments keep the same bot ID.
- **Editing a bot’s avatar.** Click the avatar in Bot Info to open its shape and colour picker. Each choice saves to the selected bot and preserves its resting expression. Reset restores Dino’s blue circle or the peer’s default shape and colour derived from its ID.
- **A face from the id rests calm.** A peer with no stored choice takes its shape and colour from a hash of its id, and its expression from the six calm ones (`neutral`, `attentive`, `happy`, `curious`, `proud`, `shy`); the other ten are picked, never assigned.
- **Bot roster colours.** The roster shares the window frame background with the navigation rail. The Bot Info avatar picker uses the raised neutral surface and lavender-blue selection ring from the [Linear design reference](https://getdesign.md/linear.app/design-md) in both appearances. Dino defaults to the lavender-blue brand accent. Peer identities use distinct hues, including coral red, ochre, orange, green and teal, coordinated with the neutral sidebar. Stored palette IDs retain their mapping across restarts. Each face is a flat fill with one round-ended stroke per eye, rasterized on the window's device-pixel grid. Every bot has white eyes in light mode and black eyes in dark mode, including during a blink. The body fill itself carries the silhouette against the sidebar in both appearances. When a peer needs the operator, its sidebar subtitle names the state until work resumes.
- **Motion that reads as alive, and only where it can be seen.** An idle bot breathes and blinks irregularly; `thinking` adds a glance side to side, `waiting_approval` a held head tilt, `blocked` one shiver that settles into a slump, and `done` one hop that lands before the check appears.
- **The face acts out what the bot is doing.** While a run works, the face follows its `activity`: `reading` scans its eyes left to right, `writing` nods quickly as if typing, `running` bounces with a spinning gear mark, `talking` shows the orbit ring of `collaborating`, and `thinking` keeps the glance and dots. Blocked and waiting on the operator win over any activity.
- **A result shows for 5 seconds, then the face rests.** When a bot's `last_outcome` changes, the face plays it once: `success` hops and shows the check, `failed` droops and shows a red cross. If no new state follows within 5 seconds, it returns to its resting face; an outcome older than a minute when the screen first sees it is not replayed. Loops start at a phase taken from the id, so a list never blinks in sync. Every size moves, down to the 16 px chips. Reduce Motion stops all of it.
- **Every avatar shows the bot's live state.** Wherever a bot's face appears (sidebars, chat notes, Board, file windows), it shows that bot's current mood, pending questions and recent completion.
- **Main is a bot like the rest.** Main defaults to `circle` · `happy` · `blue` and uses its saved avatar with the same moods and motion as peers.

Why: procedural avatars give each bot a distinct, deterministic visual identity with zero external assets or network fetches, and uppercase initials provide a reliable fallback. A calm resting face keeps a roster from looking angry or scared for no reason; flat fills keep small chips legible in dense lists, and motion at every size lets the operator see at a glance which bot is working, waiting or stuck; one-off entry motions say what changed without looping for the minutes a state can last.

Related: [Display feed](chat.md#display-feed).

## Code

| Path | Holds |
| --- | --- |
| `crates/desktop/src/shell` | The window shell: rail, root view, collapsible page sidebars and server status |
| `crates/desktop/src/views` | One folder per screen, plus shared views |
| `crates/desktop/src/client` | The signed API client, the server launcher and the live feed |
| `crates/desktop/src/client/dictation/` | Dictation session client and macOS microphone bridge |
| `crates/desktop/src/models` | Client-side models and rules for each screen |
| `crates/desktop/src/theme.rs` | Design tokens |
| `crates/desktop/src/app_menu.rs` | The macOS menus and shortcuts |
| `crates/desktop/src/views/composer` | The shared chat box: @ tags, attachments and dictation |
| `crates/desktop/src/views/spaces` | The Spaces page: folders, file tree, results and presence |
| `crates/desktop/src/views/file_window` | A file's own window: canvas, song and text editors and the team chat |
| `crates/desktop/src/views/chat/dev` | Developer mode: Context, Activity Monitor and the trace browser |
| `crates/agent/src/tracing` | The span store and its queries |
| `crates/server/src/routes/traces.rs` | Trace routes |
| `crates/server/src/metrics_service/` | Metrics queries, comparison, prompt-cache, and subscription analysis |
| `crates/server/src/routes/metrics.rs` | Metrics routes |
| `crates/server/src/routes/dictation.rs` | The dictation WebSocket |
| `crates/server/src/telegram/` | Per-bot Telegram polling, pairing, and message routing |
| `crates/server/src/routes/telegram.rs` | Per-bot Telegram connection routes |
| `crates/server/src/routes/channels.rs` | Channel review routes |

Colour, type, components and motion tokens live in `crates/desktop/src/theme.rs`; aesthetic rules are in [DESIGN_RULES.md](../../DESIGN_RULES.md).
