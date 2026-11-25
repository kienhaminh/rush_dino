---
title: "Context"
description: "What goes into a prompt, when it changes, and how skills are loaded."
---

<Info>**Status:** Built. The recall hint matches words, not meaning; see Memory read on every chat turn in [tech debt](../tech-debt.md).</Info>

## Rules

### Epoch snapshots

- **Captured once.** A conversation captures its system prompt when its context starts and keeps it across turns and server restarts. Contents and ordering are deterministic, so the prefix is identical between turns.
- **Changes wait for a boundary.** Edits to the `main` bot row or peer bot definitions in SQLite, skills, and Guidance stay pending until the conversation's next successful compaction, context reset, or idle or after-dream maintenance. Nothing rebinds a prompt between boundaries. A failed compaction keeps the existing prompt.
- **A running turn keeps its snapshot.** Active or waiting work and pending messages defer the switch; the next turn uses the refreshed prompt. Maintenance rechecks this before it publishes a summary, so a message that arrives meanwhile prevents a stale summary from being published.
- **Maintenance adopts pending changes without the operator.** An idle user conversation takes them automatically, and idle compaction shrinks reusable contexts on the operator's policy. The operator can compact a conversation by hand and can see that changes are pending.
- **An agent-owned Epoch stays with its owner.** Maintenance never replaces a bot's or a frozen run's snapshot with a generic prompt.
- **Maintenance never guesses.** A missing context measurement, an unreadable instruction store or an ambiguous provider postpones it; it does not persist missing instructions or pick between accounts.
- **Stored history is untouched.** Compaction and refresh leave the transcript and earlier Epochs intact as evidence.
- **Exception: Pinned instructions** reach the current Main conversation at once, outside the cache-stable prefix, and join the Epoch at its next refresh.
- **A fresh start loads current definitions.** Starting a conversation, resetting it or explicitly switching its provider or model reads the current bot definitions and skills; automatic per-run model selection keeps the Epoch. Memory files are always read at their current contents, independently of the Epoch.

Why: stable contents preserve the cached system prefix between turns, and a turn must run on the instructions it was admitted with. Per-turn contract checks multiply with every prompt change, each a hidden rebind that breaks the cache and makes prompt behavior hard to predict. Maintenance at defined boundaries adopts pending instructions without the operator remembering to apply them.

### Recall hint

- **Nothing from Memory is imported up front.** Identity files stay in the prompt: they are standing instructions, not recall.
- **One pointer, not content.** After the user's message a cheap lexical pass, with no model call, looks for the single most related Memory item. When one clearly relates, a short hint says where it lives and how to read it.
- **The hint is ephemeral.** It sits just before the user's message, is never saved and never reaches a later turn. The agent searches and reads further itself.

Why: importing the top Memory snippets on every turn spends tokens on material most turns never use and presents it as if read and confirmed. A pointer keeps the agent aware of what exists and leaves the reading, and the judgment of what applies, to the agent. Rejected: a model call to pick or summarize candidates, for its latency and cost on every message. Accepted cost: lexical matching misses paraphrases.

### Skills

- **Selection is validated run input.** A selected skill that is malformed, missing or disabled fails admission with a clear error; it is never silently dropped.
- **A run executes the skill it was admitted with.** The run keeps the exact loaded text and its provenance even if the file changes while queued. The skill reaches that run only and does not change the conversation's Epoch.
- **Discovery is live.** Agents search installed skills by name and description and load what is relevant; search and load read the installed files, not a catalog frozen in the Epoch. A session without discovery tools keeps a static index in its Epoch.
- **A skill never grants tools.** Selecting or loading one registers and authorizes nothing; disabled skills and tools and agent allowlists stay authoritative.
- **Updating bundled skills never destroys the operator's edits.** A skill file that is no longer shipped is removed only when its hash still matches its installed manifest; customized and untracked files stay.
- **A switched-off Space's skills are not discoverable**. Not built.

Why: a catalog frozen in the Epoch goes stale until the next compaction, while a run must execute exactly what was admitted. Lexical search avoids a graph service or a model-backed ranker.

### Context budget

- **The budget is the running model's context window, never above the cap** (272,000 tokens by default). A smaller model uses its window; a larger or unknown model uses the cap. Compaction and the context meter use the same budget.

Why: one fixed budget would compact large-window models far too early and let small-window models overflow. The cap keeps prompt cost and latency bounded on very large windows.

### Unified minimalist 2-layer prompt

- **Same DB-backed model for Main and peer bots.** Dino (`main`) is a row in the SQLite `bots` table (`id = 'main'`) alongside every peer bot. Legacy OpenClaw core markdown files (`AGENTS.md`, `SOUL.md`, `IDENTITY.md`, `BOOTSTRAP.md`, `USER.md`) are no longer injected into system prompts or used to gate onboarding.
- **Cache-first 2-layer separation.**
  - `l1_static` holds RushDino's minimal immutable harness (language matching, scoped execution + evidence-based completion, ambiguity/safety boundaries, and compact tooling/CLI index). Editing bot definitions or skills updates `l2_slow` and leaves `l1_static` byte-identical for prompt caching.
  - `l2_slow` holds the active bot's `system_prompt` and `## Rules & Permissions` from SQLite `bots`, workspace path, skill discovery/index, and compact `## Peer Bots` index for operator chats. `guidance` and `pinned_instructions` stay separate layers only when present.
- **Operational guidance is loaded on demand.** Delegation and peer bot management live in a skill; the prompt keeps a one-line pointer to it.

Why: replacing multi-file OpenClaw templates and duplicate boilerplate with a minimal 2-layer Grok-Bot prompt cuts prompt tokens, reduces latency, and makes Main behave consistently with every other bot.

### Unified multi-turn context window

- **Persistent history across turns for all bots.** Both `main` and peer bots retain multi-turn conversation history in SQLite, keep rolling `cache_breakpoint` hints on the latest persisted message, pass `prompt_cache_key = conversation_id`, and run the same automatic `85% -> 40%` compaction policy.

### Compaction

- **Contract-preserving summary.** Compaction summaries preserve active constraints and `anti_jobs`, verified facts with exact paths or IDs (never promoting unverified claims), pending or unverified work, approval decisions and refusals (as reference only), active files/artifacts/processes, and the next concrete step.

Why: free-form summaries drop boundaries and blur verified evidence with unconfirmed assumptions across long runs.

## Code

| Path | Holds |
| --- | --- |
| `crates/agent/src/epoch` | Epoch snapshots and their store |
| `crates/agent/src/engine_epoch.rs` | When a conversation's Epoch is refreshed |
| `crates/agent/src/system_prompt.rs` | Assembly of the system prompt |
| `crates/agent/src/compaction.rs` | Context compaction |
| `crates/agent/src/idle_compaction.rs` | Idle maintenance eligibility |
| `crates/common/src/core_files.rs` | Core files and their size limits |
| `crates/agent/src/recall_hint.rs` | The recall hint |
| `crates/agent/src/skill_manager.rs` | Installed skills |
| `crates/common/src/skills` | The bundled skills |
| `crates/providers/src/catalog.rs` | Model context windows and the 272k cap |
