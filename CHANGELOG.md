# Changelog

All notable user-facing changes to RushDino are listed here. Add entries under `## Unreleased`; `scripts/release.sh` promotes them into the release heading and publishes them to both CLI and Desktop GitHub Releases.

## Unreleased

* Guardrails & Dreaming: Add a deterministic `ToolInterceptor` guardrail stack (tool-output secret redaction, destructive shell command guard, stuck-loop cut-off, and a 500k cumulative token cap on unattended background runs) plus a Dreaming model selector in Settings → Server.
* Server & Clients: Support persistent SQLite-backed `Idempotency-Key` deduplication on mutating HTTP endpoints with automatic bounded retries in Desktop and CLI so transient network/server errors never duplicate mutations.
* Sandbox: Enforce a 3-zone machine-wide filesystem and egress-proxy sandbox with `[sandbox]` config overrides, automatic git-repo turn grants, git checkpoints for Undo Run, and Waiting for Approval actions (Allow Once, Allow Always, Deny) in Settings → Sandbox.
* Desktop: Rename My Space to Space as a direct local workspace at `~/.rushdino/space`, wire Settings → Usage to live `/api/metrics`, and remove unbacked panels, legacy sub-crates, and background 404 pollers.
* Team & Tasks: Delegate granular `<resource>:<action>` permissions across bots (`bots:create/update/delete/grant`, `tasks:create/assign/cancel`), coordinate parallel peers via self-picked tasks with `depends_on` ordering and `resources` locks, and remove legacy bot-to-bot mailbox/group chat overhead across server and Desktop.
* Desktop: Replace legacy Groups/Board/bot-to-bot mailbox UI with the `/api/tasks` view (dependencies, resource locks, create/cancel/delete) and unify peer chat on `bot:{id}` conversations.
* Intelligent UI: Replace the custom YAML widget DSL with a 100% pure-Rust JSX engine (`crates/desktop/jsx`) supporting streaming auto-close, `useState` hook reconciliation, and native GPUI rendering for ` ```ui ` blocks.
* Compaction: Cap effective context windows at 500k tokens, scale compaction thresholds to 80% of each model's window, and automatically compact mid-loop before background or multi-step runs overflow.
* Chat: Keep messaging bots naturally while they work—bots steer mid-task or stop cleanly on request without breaking tool history.
* Routines: Schedule recurring or one-shot background checks per bot that report natural updates directly in chat.
* Tracing: Record per-bot execution traces, token usage, and prompt-cache hit metrics via `/api/traces` and `/api/metrics`.
* Memory: All bots share one memory instead of separate notes per bot, Space and chat.

* Brain: Memory, History and Skills share one plain layout, items under short headings.

* Memory: Older memories and guidance still in use become ordinary notes; the rest is removed.
* Desktop: Prioritize local server setup and mark remote servers as Coming soon.
* Composer: Paste clipboard images, Finder files, and long text blocks; click attachments to preview.
* Composer: Pick enabled skills with `/` in Main chat and stop active runs directly.
* Dictation: Improve macOS microphone reliability and add record-and-transcribe fallback.
* Chat: Keep bot status in the transcript instead of pinning over messages and let bots answer waiting tasks directly.
* My Space: Keep local sync linked across local server port changes.
* Brain: Group Memory and Skills lists into sheets with clearer row hierarchy.
* Desktop: Remove Home and Needs You from the sidebar; bots confirm directly in chat.

## v0.2.1 (2026-12-30)

* Groups: See active bots together in one row above the message box.

* Chat: Keep table backgrounds consistent on hover and Thread actions clear of text.
* Chat: An animated avatar replaces the default Thinking label.

* Chat: Bots describe their current step in your language during longer tasks.

* Desktop: Preview files, play videos with overlay controls, and open artifacts alongside chat.
* Desktop: Sent text appears immediately. Light sweeps across bot activity below messages.
* Desktop: Navigate a shared Mac window in realtime by goal or ordered buttons.
* Desktop: Realtime navigation handles brightness shifts, unrelated app switches and brief video stalls.

* Desktop: GPT-6 can revise a pending action when the background window changes.

* Desktop: Follow the bot’s pointer and see each confirmed background click.

* Desktop: Bots can find and inspect a named background app in one step.

* Desktop: Bots can press up to eight background buttons with one review.

* Files: Open linked documents, designs, songs and videos with the Space browser off.
* Board: Track personal work in Backlog and assign it later from chat.
* Chat: Bots clarify key decisions and suggest alternatives when plans risk your goal.
* Skills: Search recognizes English word variants and prioritizes more specific matches.

* Desktop: GPT-6 Luna requests Fast for computer control and its safety reviews.

* Plugins: Enable built-in tools, skills and views together across your workspace.
* Chat: Review task submissions even with Board hidden.

* Desktop: Dino’s menu bar icon animates during computer control.
* Space: Bots load document and page authoring guidance on demand.
* Help: Bots consult the online RushDino documentation for app instructions.
* Desktop: Bots review background actions earlier and get fresh views after skipped actions.
* Chat: Answer optional choices whenever you like without blocking the bot.
* Tools: Bots run Git and GitHub CLI commands directly in Bash.
* Tools: File, team, and Space actions now share fewer tools.

* Connectors: MCP servers now require Streamable HTTP instead of legacy HTTP+SSE.

* Storage: preserve older data folders and manual backups during startup and scheduled cleanup.

* Desktop: removed the pointer above the macOS menu bar panel.

* Memory: bots recall preferences by topic and learn from verified Board corrections.

* Desktop: bot replies appear one at a time with matching sidebar previews

* Chat: bots send files separately by default, with video previews and audio waveforms

* Video: adapt review checks to the picture and sound available to each model

* Desktop: Show failed checks and verify server compatibility on connection and before app updates.

* Bots: check assumptions and results without a separate verify-work skill

* Server: opening a database now requires a completed upgrade to 0.2 or later.

## v0.2.0 (2026-12-28)

* Memory: improve local matching and optionally check paraphrases and exceptions with Jev
* Memory: recall relevant notes in chats and Board tasks within their permitted scope
* Dreaming: clean up duplicate notes locally and preserve explicit instructions
* Telegram: keep chat memory separate from private bot notes
* Board: review Kanban submissions, request changes and accept results in the drawer
* Desktop: keep Markdown tables separate from adjacent numbered list items
* Spaces: find files by folder and save new documents with missing folders automatically
* Board: preserve the agreed request and verify reserved documents before reporting completion
* Spaces: receive confirmed file links in chat when your desktop reconnects
* Bots: keep replies focused and reserve collaboration for work that benefits from it
* Bots: apply the same direct chat permissions to Dino and teammates
* Board: track prerequisites separately from task groups and show blocked work
* Spaces: edit Markdown sections concurrently and flag conflicting changes
* Board: keep agreed deliverables and draft work when teammates contribute
* Bots: answer routine questions directly and coordinate specialist work after project approval
* Board: name assignments automatically and summarize long reports with details available on demand
* Bots: use Board tasks for parallel work and messages for quick questions
* Heartbeat: deliver notices reliably when bots find something needing attention
* API: send direct messages through `POST /api/bots/:id/messages` instead of `/assign`
* Board: bots can find specialists and delegate parts of an assignment
* Board: keep task titles when revising instructions
* Board: group assignments by request and receive one combined reply in chat
* Bots: recommend a direction and confirm important open choices
* Tasks: let reviewers inspect specific My Space files without granting folder access
* Video: add timed titles, captions and per-clip zoom to bot edits
* Groups: limit mention chains and stop late replies after stopping a discussion
* Chat: protect pending questions from duplicate or ambiguous replies
* Bots: review proposed roles before creating a teammate
* Bots: Dino groups instructions by recurring duties and keeps task updates in chat
* Bots: distinguish teammates with short job titles and edit duties in Instructions
* Bots: verify saved profiles and flag conflicting edits
* Bots: each bot starts with its own Markdown identity before shared instructions
* Bots: discover skills directly and look up team context when needed
* Desktop: keep sidebar icons outlined when selected and center toolbar search fields
* Desktop: calmer look with plain surfaces, smaller corners and Liquid Glass only on menus and popovers
* Plugins: browse plugin packs in a grid that adapts to the window width
* Documents: prevent repeated lines when copying text across PDF page breaks
* Chat: verify file links automatically and open My Space or local file:// links
* Bots: replace Kanban Board and hierarchy with peer messaging, live status, and overlap warnings
* Plugins: add Plugins sidebar page, official skill packs, and streamlined built-in skills
* Desktop: align top-right header controls evenly with the window corner
* Bots: add dedicated position tags, naming validation, and a bot-management skill
* Chat: hide internal system wake rows such as system:process from transcripts
* Chat: table corner menu opens copy and CSV export options with clearer spacing below

* Video: previews sharpen sooner after scrubbing and start and replay faster
* Video: play compatible edits directly on Mac with faster reopening and smoother playhead movement
* Video: inspect cuts before playback and follow selected footage through team edits
* Video: bots check frames faster and flag changes during inspection
* Desktop: Built-in Chromium browser with pinned web comments and bot mini-threads
* CLI: target paired remote servers with `--server` and post to groups via `rushdino groups`
* Local client: bots can search and load skills installed on connected devices
* Local client: bots can inspect images, PDFs and video frames on connected devices
* Video: bots can time words, hear edited speech before export and recheck joins
* Video: bots can compare frames, cut clips and check exported videos
* Chat: sent messages stay in place instead of flashing away and rising back up

## v0.1.10 (2026-12-26)

* Desktop: only the faces of bots at work move by themselves (#560)
* Desktop: the header's round buttons are the system's own glass (#559)
* Desktop: draw what bots show in chat the way Apple does (#558)
* Desktop: one button shows and hides a chat's details (#557)
