# RushDino

RushDino is a personal multi-bot assistant platform where each bot talks with the user naturally in a single chat window while running background tasks, routines, memory consolidation, and team handoffs.

## Language

### Bots & Conversations

**Bot**:
An autonomous peer assistant identified by a unique `bot_id`, with its own editable instructions and optional model or reasoning effort override. All bots have equal standing with no parent/child hierarchy; `main` is simply the default seeded bot that cannot be deleted.
_Avoid_: Agent, assistant persona, worker, coordinator, parent bot, child bot, sub-bot

**Peer**:
Another bot on equal standing that collaborates through the shared Task queue and shared Memory.
_Avoid_: Child bot, sub-bot, helper bot, subordinate

**Conversation**:
The single ongoing chat window between the user and one bot, where direct replies and natural updates from completed background work appear.
_Avoid_: Thread, room, channel (for direct user-bot chat)

**Session**:
An isolated execution history owned by one bot—either a user-facing conversation or a background execution such as a routine run, team handoff, or dream cycle.
_Avoid_: Chat (when referring to background runs)

**Bootstrap**:
The one-time onboarding state of a fresh workspace where a new bot proactively greets the user and learns initial profile facts before dropping onboarding context permanently.
_Avoid_: Init prompt, welcome loop

**Bot Permission**:
A granular `<resource>:<action>` capability granted to a bot (`bots:create`, `bots:update`, `bots:delete`, `bots:grant`, `tasks:create`, `tasks:assign`, `tasks:cancel`). A bot with `bots:grant` may only delegate permissions it already holds.
_Avoid_: Role hierarchy, admin flag, manage_*

**Task**:
A self-contained unit of work with full `scope`, `acceptance_criteria`, optional `depends_on` prerequisites, and `resources` locks placed in the shared queue for idle peers to claim autonomously (or directed via `assigned_to`), executed in an isolated session, and reported back to its creator.
_Avoid_: Ticket, card, board item, sub-task worker, bot group chat, bot mailbox

### Memory & Dreaming

**Memory**:
A durable structured record stored in the shared knowledge base, typed as either a persistent `rule` (injected into bot context) or an `episode` (a raw observation linked to its source session), scoped as `shared` or to a specific bot.
_Avoid_: Note (as the domain entity), fact store

**Dream**:
A scheduled nightly agentic consolidation pass that reviews finished sessions and recent episodes against source messages, promotes corroborated patterns into rules, and prunes stale records.
_Avoid_: Memory sync, background summarizer

### Routines

**Routine**:
A scheduled recurring (`interval` or `cron`) or one-shot (`once`) background check owned by one bot that runs in an isolated session and messages the user naturally in the bot's conversation only when there is something worth reporting.
_Avoid_: Agent loop, playbook, routine goal, cron job

### Plugins & Skills

**Plugin**:
An installable, toggleable capability bundle (built-in or local) providing tools and skills—`browser` and `computer-use` are enabled by default while opt-in built-ins start disabled—discovered at runtime without breaking a live conversation's prompt cache.
_Avoid_: Catalog, extension pack

**Skill**:
A Markdown playbook of domain instructions and optional reference files loaded on demand through progressive disclosure.
_Avoid_: Playbook, prompt template

### Intelligent UI

**UI Program**:
A pure-Rust compiled JSX + lightweight JS block (` ```ui ` or ` ```jsx live `) parsed incrementally with tag auto-closing, evaluated in a step-bounded sandbox with `useState` hook reconciliation (`crates/desktop/jsx`), and rendered directly onto native GPUI components (`crates/desktop/src/render/`).
_Avoid_: Custom YAML widget DSL, WebView widget, native_ui

### Providers & Telemetry

**Provider Profile**:
A named connection to an LLM vendor or gateway (subscription OAuth or API key) supplying models, prompt-cache policy, and compaction behavior.
_Avoid_: Model tier, backend

**Compaction**:
A cache-preserving summary pass that folds older turns of a long session into a concise checkpoint—triggered either near the context limit or right before the provider's prompt cache expires.
_Avoid_: History trim, context reset

**Trace**:
A hierarchical execution record of one bot operation (`turn`, `routine`, `compaction`, `dream`, `greeting`) composed of spans (`llm_call`, `tool_call`) attributed to a `bot_id`, used for debugging, token usage, and prompt-cache hit metrics.
_Avoid_: Trace root (for a trace summary), run log

### Security & Sandbox

**Sandbox**:
The 3-Zone machine-wide execution boundary (`Zone 0` hard-denied core + env-aware smart secret defaults + `[sandbox]` config, `Zone 1` default/dev-cache/grant/implicit-turn-grant allow, `Zone 2` ask-to-write/connect) enforced across file tools, OS-contained shells, and the local egress proxy.
_Avoid_: Jail, container, shell guard

**Grant**:
A scoped folder (`path`) or hostname (`host`) allowance for a specific `bot_id` beyond Zone 1 defaults—either a persistent operator-approved record, an ephemeral implicit turn grant derived solely from the operator's direct chat message (expanded to the git repository root when inside a repo), or a pending request awaiting **Allow Once**, **Allow Always**, or **Deny**.
_Avoid_: Whitelist, allowlist entry, exception rule

**Checkpoint**:
A non-destructive git repository snapshot captured once per run before a bot's first write, enabling **Undo Run** in Settings › Sandbox to restore tracked files and remove newly added untracked files while keeping commits intact.
_Avoid_: Rollback point, stash backup, undo log
