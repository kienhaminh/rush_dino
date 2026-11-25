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
- **The web listener is a gateway.** It admits a request only with an allowed `Host`, a matching `Origin` and same-origin fetch metadata, and a write only with a same-origin `Origin`. An API request also needs a browser session, which only a one-time launch link from `rushdino open` starts; each browser opens its own. A request carrying a caller token is refused. Admitted requests run as the operator.
- **Tailscale is the only remote way in.** Enabling remote access requires a running Tailscale with a MagicDNS name and publishes through Tailscale Serve. The listener binds only loopback or Tailscale addresses, and Funnel requests are refused, so the app is never public. Tailnet ACLs decide who reaches it; a browser there still needs a launch link.
- **A development gateway applies the same rules.** Frontend development and a desktop-launched backend use a separate gateway with the same launch link, session and origin checks.
- **Paths, not hashes.** Navigation uses browser history paths, and both hosts serve the app shell for a workspace path on direct entry and refresh; missing assets and API routes keep their own responses.
- **Web first.** The macOS app follows the web app and shares its server contracts.

Why: a headless server has no JavaScript runtime to run a separate gateway, and a loopback-only gateway leaves a server reached over SSH or Tailscale without a UI. An SSH tunnel is rejected as the supported path because each operator would have to get forwarding and ports right.

### Workspace

- **Compact outer rail.** On desktop, the outermost rail keeps **Home** (Dino and all bots) at top, **Brain** directly below Home (without a search icon; `⌘K` opens quick search across pages and bots), **Spaces** below the divider (strictly to enable, disable, and uninstall Space extensions, with no extra Space navigation links), and **Settings** pinned at the bottom.
- **Home is a Bots workspace.** The Home sidebar pins **Dino** prominently at top, followed by peer bots stored in SQLite with their live mood and latest task or message preview. Creating bots (via the `+` button modal), switching between Dino (`/chat`) and peer bots (`/chat/:agentId`), and managing bots happen directly on Home without a separate `/agents` page; selecting a peer bot opens a direct conversation view backed by its inbox (`GET /api/team-activity?agent=<id>` and `POST /api/agents/:id/assign`), displaying inter-bot handoffs inline.
- **Right-hand Bot Info panel.** The collapsible right panel follows the active Home selection: on Dino, it shows status, `Activity` and `Contract` views (reading Dino's DB-backed contract and rules with inline editing), Running tasks, Connectors, Local CLIs, and Developer-mode diagnostics (`Context`, `Activity Monitor`); on a peer bot, it shows its Bot Contract (`Rules`, `Owns`, `Won't do`, `Oversight`, `Proof`), live mood, inline editing, deletion (for non-Space bots), resume control when paused, and recurring loops (`Routines`).
- **Guided auth and provider-free reads.** Missing browser sessions (`401 No browser session`) show a guided launch-link card with the `rushdino open` command rather than a generic connection failure. Read-only Home, Spaces, Team Activity, and Loops views remain browsable before an LLM provider is connected.
- **A reply is Markdown.**
- **Main speaks in bubbles.** Each `send_user` message is its own bubble, shown while the run continues; completion changes the working indicator, not the delivered bubbles. Progress messages are stored apart from model messages, so they cannot split an assistant and tool-result group, and an identical final copy of a sent message is not another bubble. Reset clears them. `send_user` takes text only and reaches the conversation of its own run; delegates and background agents do not hold it. The loop rules are in [Harness](tools-and-commands.md#harness).
- **The operator steers a run by sending a message** while it continues. Cancelling a run is an API action, not a chat control.
- **Work status stays compact.** Chat shows that work is in progress; with Developer mode on, it opens the trace on demand.
- **A sent message is never silently lost or duplicated.** The outgoing bubble stays until the conversation holds its persisted counterpart. A failed send keeps its text and selected skills across navigation and reload until it is persisted or the operator dismisses it, and an uncertain send needs explicit confirmation before it is sent again.
- **The model choice is the operator's or Auto.** The picker offers Auto and explicit provider and model choices; an explicit choice is local to that browser and applies to the next turn. It is disabled during a run, so steering cannot replace the model the run froze. Settings owns connection credentials and testing.
- **Prompt changes wait for their boundary.** A prompt change stays pending until its Epoch boundary; the pending state is shown without replacing the transcript or draft.
- **The context view shows what was sent.** When Developer mode is on, the Context panel shows the share of the context window used, Compact session, the token breakdown, and the sent request, which reads the request recorded for the latest successful primary call, not reconstructed history. Snapshots are redacted before they are stored, bounded with explicit truncation markers, hold no media, are read on demand through an operator-only route and are deleted with their trace.
- **A measurement that is missing is shown as unavailable,** never as zero or empty: cache hit rate, context occupancy and quota alike.
- **Connection state is recorded, not probed.** A saved key alone is unverified and editing it clears the previous check. The quota rail shows only subscription providers whose recorded check succeeded and reads that state without calling the provider.

Why: a conversation needs useful updates without turning every internal step into another message, and the operator must be able to trust what the screen claims: that a message was sent once, which model answers, what the model was given and whether a number was measured.

### Developer mode

- **Off by default.** A new browser starts with Developer mode off, so the app shows only what the operator needs to work with the team.
- **A per-browser setting.** The toggle lives in Settings › General and is stored in that browser, like the theme. It changes no server configuration, and the server records traces, spans and context snapshots either way.
- **What it hides when off:**
  - the trace button on each message, and with it the trace browser;
  - the Context panel (context share, Compact session, token breakdown, and the sent request);
  - the Activity Monitor in the runtime panel;
  - every Metrics tab except Overview; a link to a hidden tab opens Overview;
  - Log level under Settings › Runtime and the Runtime home row under Local server.
- **What stays in both modes:** running tasks, connectors, the model picker, quota, the Home bots workspace and Brain screen, and the macOS menu bar.
- **Display only.** Hiding a tool never changes what is recorded, measured or enforced, and a hidden setting keeps its saved value.

Why: most of the time the operator talks to the team and does not need span trees, token breakdowns or host load; those tools stay one switch away for debugging and tuning.

### Dictation

- **Dictation is part of the core**. The web composer uses the server's dictation service through the authenticated browser session; no backend credential reaches browser code.
- **The draft is the operator's.** Transcription is inserted into the draft the operator reviews and sends; stopping finalizes the current phrase before the message can be sent. A failed session releases the microphone, keeps the draft and shows the service's error so the operator can retry.
- **Its own audio WebSocket,** admitted by the same origin and session checks as the API, on both web hosts.
- **Requirements.** The service is available when its macOS, Codex CLI and connected OpenAI requirements are met.

Why: an operator can dictate into the same draft they review and send, without exposing backend credentials to the browser.

### Avatars

- **Initials.** Web and native avatars show the uppercase first character of the agent's display name, then of its ID, then `?`. Personality and role routing do not depend on the avatar.
- **The mascot is separate.** The branded Dino keeps its own assets and animation;

Why: an avatar only has to tell agents apart, and initials do that with nothing to generate, check or serve.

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
| `web/src/features/settings/developerMode.ts` | The Developer mode setting |
| `web/src/components/ui` | The shared design-system components |
| `crates/server/src/web_host.rs` | The embedded web host and its gateway rules |
| `crates/cli/src/tailscale.rs` | Tailscale Serve setup |
| `crates/server/src/routes/browser_sessions.rs` | Launch links and browser sessions |
| `crates/agent/src/tracing` | The span store and its queries |
| `crates/server/src/routes/traces.rs` | Trace routes |
| `crates/server/src/routes/metrics.rs` | Metrics routes |
| `crates/server/src/routes/dictation.rs` | The dictation WebSocket |
| `macos` | The macOS app |
| `macos/Sources/RushDinoMac/Views/MenuBarContent.swift` | The macOS menu-bar menu |

Colour, type, components and motion are specified in [Design](../design.md).
