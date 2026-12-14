---
title: "Context"
description: "What goes into a prompt, when it changes, and how skills are loaded."
---

<Info>**Status:** Built. Memory and skills are discovered on demand; lexical search can miss paraphrases.</Info>

## Rules

### Live deterministic system prompt

The [catalog](../../crates/catalog/README.md) contains the Markdown prompt fragments and YAML tool declarations embedded at build time. Rust assembles each turn from these files and the current bot, operator and workspace data.

- Workspace turns initially offer `bash` and `read` for computer work. Additional file search, editing and process tools load on demand. Outside chats receive a filtered list based on the current sender and receipt. When an authenticated group request can use the shell, its Git guidance travels with that tool. Fixed review scopes retain their explicit tool lists.
- **Role instructions** come from configured `rules` and applicable operator pins. The initial prompt stays independent of the job. A direct chat can add a private instruction to the bot. The team roster shows configured duties and a short label, with no personal pins. The `manage_bots` schema loads on demand in direct desktop conversations. Peers see only the actions and profile fields they can use. Telegram omits both `manage_bots` and `channel_roles` from discovery. Updating a role leaves the generated name and personality intact unless the operator also requests a profile change.

The initial prompt preview contains the generated name, editable personality and optional temperament. On each turn, Main and peers share one system prompt assembled from the current SQLite bot definition and the context allowed for that turn. Editing a bot or pin affects later turns; on-demand discovery reads current stored material. Admitted runs retain their inputs.

- **Core rules** use the user's language for replies unless another language is requested. Internal work and tool discovery use English. Preserve exact inputs, names and paths. The rules also cover audience, scope, verification, blocked work, credentials and the meaning of message timestamps. Account and service IDs stay in traces. The request determines the deliverable and format. The bot chooses the method.
- **Tools** describe their actions and arguments in their schemas. Only active tools contribute additional guides, such as Git safety. The runtime enforces permissions and limits.
- **Bot identity** uses the current display name on every turn. The editable Personality field (API `systemPrompt`) holds only the body. Omitting the field preserves it on update. An empty string clears the body and keeps the generated identity. The roster description remains separate.
- **Bot context** includes identity, configured temperament, operator rules and applicable pins and context policy. Workspace details appear where needed. The selected run skill carries its admitted text. Learned self notes and rules, Guidance, personal lessons, task logs, Memory hints, assigned skill text and the team roster are not automatically inserted; use the available discovery tools when relevant.
- **Delivery** adds the relevant surface hint. Main, peers, sessions, internal groups and paired Telegram DMs default to a conversational answer in one to three sentences. Keep the outcome, important links and blockers in chat. Deliver substantial detail as a document without asking, unless the operator requests it inline. Skip routine recaps and duplicate files. Desktop uses Markdown [Results](spaces.md#results). Paired Telegram DMs use a document with a short caption. Delivery hints stay fixed per surface. Tool actions and destination lookup stay in the on-demand schemas. If delivery fails, explain briefly and include the key information. Telegram uses an exact `[NO_REPLY]` signal to suppress an unnecessary post. Structured jobs retain their own output contracts.
- **Cache stability** keeps changing input out of the system prefix. Handoff details travel with the incoming message, and compaction leaves the stored transcript intact.

Repository instructions arrive separately through [repository context](tools-and-commands.md#repository-context). RushDino does not seed legacy Markdown persona files. On a fresh install, the server seeds one static English welcome bubble in `desktop` without calling a model; when the operator replies, Main receives ephemeral bootstrap guidance until preferences are saved, Main is edited, the chat is reset, or the opening two turns finish.

### Prompt ownership and delivery

- Shared rules cover scope, evidence, privacy and language. Main coordinates the result. Peer review alone does not pause implementation for operator approval. An explicit request to review a proposed direction does.
- A fresh database seeds Main's personality and rules from the Markdown catalog. Existing bot profiles retain their stored values. Onboarding saves standing instructions and facts or preferences the operator explicitly asks the bot to remember.
- The originating channel determines the trust boundary. An outside message relayed to a teammate retains outside restrictions. Its answer goes back to the teammate. Only direct channel receipts use the public delivery instructions.
- A scheduled run gets destination guidance at admission. Main falls back to the desktop. A peer routine without an originating chat records its result privately. Only a quiet run gets the `[NO_UPDATE]` instruction. This is separate from suppressing a Telegram post with `[NO_REPLY]`.
- Debug logs identify the prompt revision, audience, additional guidance and tool names. Prompt bodies, operator pins and skill contents are excluded from these events.

### Cross-turn prompt caching

- **Stable prefix before the latest user message.**
  - Turn timestamps (`[sent <local-rfc3339> | <timezone> | request <id>]` for admitted messages) are stamped deterministically from each user message's persisted `created_at` onto outgoing model requests without mutating the stored display text in SQLite and without injecting an ephemeral clock message that disappears on the next turn.
  - Because no ephemeral message sits inside the prior-turn history, the entire Turn N transcript — including large tool calls and tool outputs — remains byte-identical at the start of Turn N+1.
- **Stable Responses API message IDs.** Assistant message IDs passed to the OpenAI Responses API derive deterministically from `msg.id` (`msg_<sanitized>`), never from array index, so shifts earlier in the array cannot renumber later turns.
- **Provider cache hints.** OpenAI and Codex Requests set `prompt_cache_key = conversation_id` (and Codex sends the `session_id` routing header). Anthropic sets `cache_control: ephemeral` on the system prompt and on a rolling breakpoint at the latest persisted history message.

Why: inserting an ephemeral clock message before the last user turn and numbering assistant items by array index invalidated every byte from the prior turn onward — including multi-kilotoken tool outputs — on the first call of the following turn. Stamping each user turn deterministically and deriving IDs from message IDs keeps cross-turn prefixes intact.

Dreaming calls have a separate stable prefix per stage. The harness hashes the stage, system text and any tool schemas for the routing key. Evidence, check results and variable work stay after the stable instructions. Dreaming diagnostics never enter the initial bot prompt.

### On-demand context

- **Memory is searched when needed.** The `memory` tool searches material available to the current turn. No passive recall hint is added to a message.
- **Pinned instruction budget notices.** When a detected follow-up instruction exceeds the active pin budget, an idempotent progress notification warns the operator instead of dropping it silently.
- **Empty tool turns.** When the provider signals a tool call with neither a parsed call nor reply text, the runtime requests a corrected call once. A second empty tool signal fails the turn. The correction stays out of chat history.
- **Tool schemas are loaded per turn.** In workspace chat, [tool discovery](tools-and-commands.md#harness) appends selected schemas after a search. Ambiguous results return short candidates until the bot chooses a name. The ordered list stays stable between searches. A new turn drops the extra schemas, even when history contains earlier calls.
- **Direct work context.** In direct desktop turns with Board tools, Main and peers receive their role description and a temporary snapshot of up to six recently updated assignments in progress, blocked or awaiting review. Task titles are data. The snapshot stays out of the stable prefix, group chat and external deliveries. Bots can check the full Board and reporting lines on demand.
- **Analysis and review.** In direct operator work, bots use evidence to assess consequential uncertainty and [share a proposal for review](team.md#coordinating-work) when warranted. The bot chooses the format.
- **Roster and skills are discovered through tools.** In direct desktop chats and sessions, the bot gets stable guidance to search for relevant skills before substantial work and to [involve specialists](team.md#coordinating-work) when appropriate. This guidance depends on enabled workspace tools. It stays out of shared, external and background turns. No task classifier, roster or skill contents are added to the prefix. The search description points to available tools. `team_tasks` lists and inspects bots. `skill_search` and `skill_load` find and read installed skills.

### Skills

- **Selection is validated run input.** A selected skill that is malformed, missing or disabled fails admission with a clear error; it is never silently dropped.
- **A run executes the skill it was admitted with.** The run keeps the exact loaded text and its provenance even if the file changes while queued. The skill reaches that run only.
- **Discovery is live.** Agents search installed skills by name and description and load what is relevant; search and load read the installed files directly.
- **Product marketing.** Bots can discover and load `product-marketing` for audience research, product positioning, sales copy and verification of claims against shipped capabilities.
- **Visual work.** The bundled `visual-design` skill guides project research, composition and inspection of rendered artifacts. Bots can discover it through `skill_search` and choose whether to load it. It does not prescribe a particular project style or rendering tool.
- **Design decisions.** Use `visual-research` for references, `art-direction` for comparing studies, `design-handoff` for sharing the selected design, `visual-critique` for independent inspection and `design-iteration` for revising against a previous render. Each is independently searchable. The [visual tools](tools-and-commands.md#images) let a capable model inspect the result.
- **Frontend specializations.** `frontend-design` covers art direction and product UI, `emil-design-eng` covers transitions, gestures and component behavior, and `modern-web-guidance` covers platform and accessibility decisions. They include local, licensed reference material, including twelve selected Chrome guides. A bot can read individual references relative to the path returned by `skill_load`. No package installation or network access is needed. A teammate working on a specialist assignment searches for its own guidance because loading a skill in one turn does not load it for other bots.
- **A skill never grants tools.** Selecting or loading one registers and authorizes nothing; the workspace catalog and action checks still apply.
- **Updating bundled skills never destroys the operator's edits.** A skill file that is no longer shipped is removed only when its hash still matches its installed manifest; customized and untracked files stay.

Why: live discovery reads installed files directly while an admitted run stays pinned to the skill text it started with. Lexical search avoids a graph service or a model-backed ranker.

### Context budget

- **The budget is the running model's context window, never above the cap** (272,000 tokens by default). Static catalog entries (OpenAI, Anthropic) and live gateway catalog windows (OpenRouter, OpenCode, Vercel) propagate into a shared lookup; any larger or unknown model is capped at `DEFAULT_CONTEXT_CAP`. Compaction accounts for active tool schemas alongside the system prompt and messages (`needs_compaction_with_tools`), using the same budget as the context meter.

Why: one fixed budget would compact large-window models far too early and let small-window models overflow. The cap keeps prompt cost and latency bounded on very large windows.

### Unified multi-turn context window

- **Persistent history across turns for all bots.** Both `main` and peer bots retain multi-turn conversation history in SQLite, keep rolling `cache_breakpoint` hints on the latest persisted message, pass `prompt_cache_key = conversation_id`, and run the same automatic `85% -> 40%` compaction policy.

### Compaction

- **Contract-preserving summary.** Compaction summaries preserve active constraints and task boundaries, verified facts with exact paths or IDs (never promoting unverified claims), pending or unverified work, operator decisions and refusals (as reference only), active files/artifacts/processes, and the next concrete step.

Why: free-form summaries drop boundaries and blur verified evidence with unconfirmed assumptions across long runs.

## Code

| Path | Holds |
| --- | --- |
| `crates/agent/src/system_prompt.rs` | Bot identity and shared runtime instructions |
| `crates/agent/src/reply_surface.rs` | Delivery hints for desktop and paired Telegram replies |
| `crates/agent/src/engine/bootstrap.rs` | Engine bootstrap and live prompt context wiring |
| `crates/agent/src/fresh_bootstrap.rs` | Fresh-install welcome greeting and ephemeral bootstrap handoff state |
| `crates/agent/src/runtime_context.rs` | Explicit `ToolExecutionContext` scope and deterministic user-turn `[sent ...]` timestamp formatting |
| `crates/agent/src/prompt_cache.rs` | Per-request `prompt_cache_key` and timestamp stamping |
| `crates/agent/src/compaction.rs` | Context compaction |
| `crates/agent/src/idle_compaction.rs` | Idle maintenance eligibility |
| `crates/agent/src/skill_manager.rs` | Installed skills |
| `crates/common/src/skills` | The bundled skills |
| `crates/providers/src/catalog/` | Model context windows and the 272k cap |
