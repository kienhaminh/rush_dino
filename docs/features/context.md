---
title: "Context"
description: "What goes into a prompt, when it changes, and how skills are loaded."
---

<Info>**Status:** Built. The recall hint uses SQLite FTS5 BM25 keyword ranking rather than semantic similarity; see Memory read on every chat turn in [tech debt](../tech-debt.md).</Info>

## Rules

### Live deterministic system prompt

- **Built live per turn, one flat prompt.** Each turn builds one deterministic system prompt directly from the live `bots` row in SQLite, active skills, sorted peer bots, active Dreaming guidance, active pinned instructions, reply-surface hint, and any explicitly selected run skills. There are no frozen Epoch snapshots, pending-change queues, manual prompt refreshes, idle-rebind workers, or `l1_static` / `l2_slow` / `l3_fast` layer splits.
- **Deterministic ordering.** Tool definitions, skill lists, and peer bot lists are sorted by name before assembly so unchanged configuration yields a byte-identical system prompt across turns and restarts.
- **Stored history stays separate and untouched.** Compaction summarizes older model context without deleting the transcript; edits to bots, skills, guidance, or pins apply directly on the next turn while an in-flight turn finishes with the prompt it was admitted with.

Why: frozen per-conversation Epoch snapshots and automatic idle rebinds added ~1,650 lines of state, background workers, and subtle cache invalidations while still breaking prefix caches whenever an idle timer fired. A single live deterministic prompt gives predictable immediate edits without stale bindings.

### Cross-turn prompt caching

- **Stable prefix before the latest user message.**
  - Turn timestamps (`[sent <local-rfc3339> | <timezone>]`) are stamped deterministically from each user message's persisted `created_at` onto outgoing model requests without mutating the stored display text in SQLite and without injecting an ephemeral clock message that disappears on the next turn.
  - Because no ephemeral message sits inside the prior-turn history, the entire Turn N transcript — including large tool calls and tool outputs — remains byte-identical at the start of Turn N+1.
- **Stable Responses API message IDs.** Assistant message IDs passed to the OpenAI Responses API derive deterministically from `msg.id` (`msg_<sanitized>`), never from array index, so shifts earlier in the array cannot renumber later turns.
- **Provider cache hints.** OpenAI and Codex Requests set `prompt_cache_key = conversation_id` (and Codex sends the `session_id` routing header). Anthropic sets `cache_control: ephemeral` on the system prompt and on a rolling breakpoint at the latest persisted history message.

Why: inserting an ephemeral clock message before the last user turn and numbering assistant items by array index invalidated every byte from the prior turn onward — including multi-kilotoken tool outputs — on the first call of the following turn. Stamping each user turn deterministically and deriving IDs from message IDs keeps cross-turn prefixes intact.

### Recall hint

- **Nothing from Memory is imported up front.**
- **One pointer, not content.** After the user's message a fast SQLite FTS5 BM25 lookup, with no model call, looks for the top related Memory candidates. When one clearly relates, a short hint says where it lives and how to read it.
- **Pinned instruction budget notices.** When a detected follow-up instruction exceeds the active pin budget, an idempotent progress notification warns the operator instead of dropping it silently.
- **The hint is ephemeral.** It sits just before the user's message, is never saved and never reaches a later turn. The agent searches and reads further itself.

Why: importing the top Memory snippets on every turn spends tokens on material most turns never use and presents it as if read and confirmed. A pointer keeps the agent aware of what exists and leaves the reading, and the judgment of what applies, to the agent. Rejected: a model call to pick or summarize candidates, for its latency and cost on every message. Accepted cost: lexical matching misses paraphrases.

### Skills

- **Selection is validated run input.** A selected skill that is malformed, missing or disabled fails admission with a clear error; it is never silently dropped.
- **A run executes the skill it was admitted with.** The run keeps the exact loaded text and its provenance even if the file changes while queued. The skill reaches that run only.
- **Discovery is live.** Agents search installed skills by name and description and load what is relevant; search and load read the installed files directly. A session without discovery tools receives the current skill index in its prompt.
- **A skill never grants tools.** Selecting or loading one registers and authorizes nothing; the workspace catalog and action checks still apply.
- **Updating bundled skills never destroys the operator's edits.** A skill file that is no longer shipped is removed only when its hash still matches its installed manifest; customized and untracked files stay.

Why: live discovery reads installed files directly while an admitted run stays pinned to the skill text it started with. Lexical search avoids a graph service or a model-backed ranker.

### Context budget

- **The budget is the running model's context window, never above the cap** (272,000 tokens by default). Static catalog entries (OpenAI, Anthropic) and live gateway catalog windows (OpenRouter, OpenCode, Vercel) propagate into a shared lookup; any larger or unknown model is capped at `DEFAULT_CONTEXT_CAP`. Compaction accounts for active tool schemas alongside the system prompt and messages (`needs_compaction_with_tools`), using the same budget as the context meter.

Why: one fixed budget would compact large-window models far too early and let small-window models overflow. The cap keeps prompt cost and latency bounded on very large windows.

### Unified minimalist flat prompt

- **Same DB-backed model for Main and peer bots.** Dino (`main`) and every peer bot live solely as rows in the SQLite `bots` table (`id = 'main'` for Dino); no legacy OpenClaw core markdown templates (`AGENTS.md`, `SOUL.md`, `IDENTITY.md`, `BOOTSTRAP.md`, `USER.md`, `TOOLS.md`, `HEARTBEAT.md`, `BOOT.md`) are seeded or read.
- **One deterministic Markdown prompt.** Both Main and peer bots assemble through `system_prompt.rs`: Core rules, the guides the active tools bring, active bot identity (`system_prompt`, temperament, `## Rules`, `## Self Notes`, assigned skills), the skill index (only when the bot has no `skill_search`), sorted `## Peer Bots`, workspace path, recent task log, and optional `## Learned guidance` / `## Pinned instructions` render into one deterministic `system` message—with no ephemeral user-context suffix or `## Oversight Level` / contract boilerplate.
- **Each instruction lives in one place.** A tool's description says what it does and when to use it. A tool adds a guide (`Tool::prompt_guide`) only for a rule its description cannot carry (today: git safety from `bash`); `SessionToolContext::active_prompt_guides` collects the active tools' guides in name order and the builder prints them under `## Tooling` without naming any tool, so a new tool never edits `system_prompt.rs`. The prompt does not list the tools (their schemas do), repeat a description, or list operator-only actions (the server refuses them); a per-turn block does not repeat what the turn's message already says.

Why: storing every bot in SQLite `bots` with one flat deterministic prompt eliminates disk template drift, cuts prompt tokens, reduces latency, and makes edits apply predictably on the next turn.

### Unified multi-turn context window

- **Persistent history across turns for all bots.** Both `main` and peer bots retain multi-turn conversation history in SQLite, keep rolling `cache_breakpoint` hints on the latest persisted message, pass `prompt_cache_key = conversation_id`, and run the same automatic `85% -> 40%` compaction policy.

### Compaction

- **Contract-preserving summary.** Compaction summaries preserve active constraints and task boundaries, verified facts with exact paths or IDs (never promoting unverified claims), pending or unverified work, operator decisions and refusals (as reference only), active files/artifacts/processes, and the next concrete step.

Why: free-form summaries drop boundaries and blur verified evidence with unconfirmed assumptions across long runs.

## Code

| Path | Holds |
| --- | --- |
| `crates/agent/src/system_prompt.rs` | Assembly of the flat system prompt |
| `crates/agent/src/engine/bootstrap.rs` | Engine bootstrap and live prompt context wiring |
| `crates/agent/src/runtime_context.rs` | Explicit `ToolExecutionContext` scope and deterministic user-turn `[sent ...]` timestamp formatting |
| `crates/agent/src/prompt_cache.rs` | Per-request `prompt_cache_key` and timestamp stamping |
| `crates/agent/src/compaction.rs` | Context compaction |
| `crates/agent/src/idle_compaction.rs` | Idle maintenance eligibility |
| `crates/agent/src/recall_hint.rs` | The recall hint |
| `crates/agent/src/skill_manager.rs` | Installed skills |
| `crates/common/src/skills` | The bundled skills |
| `crates/providers/src/catalog/` | Model context windows and the 272k cap |
