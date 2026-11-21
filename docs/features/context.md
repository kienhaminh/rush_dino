---
title: "Prompts, context and skills"
description: "What goes into a prompt, when it changes, and how skills are loaded."
---

- **A prompt is an Epoch snapshot.** A conversation captures its system prompt when its context starts and keeps it across turns and restarts, so the cached prefix stays identical.
- **Changes wait for a boundary.** Edits to instruction files, preferences, indexes and Guidance apply at the next compaction, reset, or idle or after-dream maintenance. A running turn keeps its snapshot.
- **Compaction** summarizes older model context and keeps the full stored transcript. Idle conversations are compacted on the operator's policy.
- **Core files** (`AGENTS.md`, `SOUL.md`, `USER.md`, `IDENTITY.md`, `BOOTSTRAP.md`) carry Main's identity and rules, each with a size limit.
- **Memory is not loaded up front.** When Memory clearly relates to a message, one short recall hint points to it and the agent reads further itself.
- **Skills are searched live and loaded on demand.** A run keeps the exact skill text it was admitted with. A skill never grants a tool.
- **The context budget follows the model,** capped at 272k tokens.

## Status

Built. The recall hint matches words, not meaning; see Memory read on every chat turn in [tech debt](../tech-debt.md).

## Rules

### A prompt is an Epoch snapshot that changes only at a boundary

- **Captured once.** A conversation captures its system prompt when its context starts and keeps it across turns and server restarts. Contents and ordering are deterministic, so the prefix is identical between turns.
- **Changes wait for a boundary.** Edits to instruction files, user preferences, the skill and agent indexes, Guidance and RushDino's own prompt text stay pending until the conversation's next successful compaction, context reset, or idle or after-dream maintenance. Nothing rebinds a prompt between boundaries. A failed compaction keeps the existing prompt.
- **A running turn keeps its snapshot.** Active or waiting work and pending messages defer the switch; the next turn uses the refreshed prompt. Maintenance rechecks this before it publishes a summary, so a message that arrives meanwhile prevents a stale summary from being published.
- **Maintenance adopts pending changes without the operator.** An idle user conversation takes them automatically, and idle compaction shrinks reusable contexts on the operator's policy. The operator can compact a conversation by hand and can see that changes are pending.
- **An agent-owned Epoch stays with its owner.** Maintenance never replaces a teammate's or a frozen run's snapshot with a generic prompt.
- **Maintenance never guesses.** A missing context measurement, an unreadable instruction store or an ambiguous provider postpones it; it does not persist missing instructions or pick between accounts.
- **Stored history is untouched.** Compaction and refresh leave the transcript and earlier Epochs intact as evidence.
- **Exception: Pinned instructions** reach the current Main conversation at once, outside the cache-stable prefix, and join the Epoch at its next refresh.
- **A fresh start loads current files.** Starting a conversation, resetting it or explicitly switching its provider or model reads the current instructions; automatic per-run model selection keeps the Epoch. Memory files are always read at their current contents, independently of the Epoch.

Why: stable contents preserve the cached system prefix between turns, and a turn must run on the instructions it was admitted with. Per-turn contract checks multiply with every prompt change, each a hidden rebind that breaks the cache and makes prompt behavior hard to predict. Maintenance at defined boundaries adopts pending instructions without the operator remembering to apply them.

### Memory loads passively, with a recall hint

- **Nothing from Memory is imported up front.** Identity files stay in the prompt: they are standing instructions, not recall.
- **One pointer, not content.** After the user's message a cheap lexical pass, with no model call, looks for the single most related Memory item. When one clearly relates, a short hint says where it lives and how to read it.
- **The hint is ephemeral.** It sits just before the user's message, is never saved and never reaches a later turn. The agent searches and reads further itself.

Why: importing the top Memory snippets on every turn spends tokens on material most turns never use and presents it as if read and confirmed. A pointer keeps the agent aware of what exists and leaves the reading, and the judgment of what applies, to the agent. Rejected: a model call to pick or summarize candidates, for its latency and cost on every message. Accepted cost: lexical matching misses paraphrases.

### Skills are run-scoped and discovered live

- **Selection is validated run input.** A selected skill that is malformed, missing or disabled fails admission with a clear error; it is never silently dropped.
- **A run executes the skill it was admitted with.** The run keeps the exact loaded text and its provenance even if the file changes while queued. The skill reaches that run only and does not change the conversation's Epoch.
- **Discovery is live.** Agents search installed skills by name and description and load what is relevant; search and load read the installed files, not a catalog frozen in the Epoch. A session without discovery tools keeps a static index in its Epoch.
- **A skill never grants tools.** Selecting or loading one registers and authorizes nothing; disabled skills and tools and agent allowlists stay authoritative.
- **Updating bundled skills never destroys the operator's edits.** A skill file that is no longer shipped is removed only when its hash still matches its installed manifest; customized and untracked files stay.
- **A switched-off Space's skills are not discoverable**. Not built.

Why: a catalog frozen in the Epoch goes stale until the next compaction, while a run must execute exactly what was admitted. Lexical search avoids a graph service or a model-backed ranker.

### The context budget follows the model, capped at 272k

- **The budget is the running model's context window, never above the cap** (272,000 tokens by default). A smaller model uses its window; a larger or unknown model uses the cap. Compaction and the context meter use the same budget.

Why: one fixed budget would compact large-window models far too early and let small-window models overflow. The cap keeps prompt cost and latency bounded on very large windows.

### Core prompt files are bounded, and onboarding ends at an Epoch boundary

- **Size limits.** `AGENTS.md` and `BOOTSTRAP.md` carry at most 8,000 characters into Main's prompt, `SOUL.md` and `USER.md` 4,000, `IDENTITY.md` 2,000. Saving a longer file through RushDino is refused; one edited longer outside RushDino reaches the prompt cut and marked.
- **Onboarding ends at a boundary.** `BOOTSTRAP.md` leads the prompt until `IDENTITY.md` differs from its template. The switch to `AGENTS.md` happens only when a new Epoch is frozen, so a running turn's prompt never changes.

Why: unbounded hand-written files grow every request. Ending onboarding anywhere but an Epoch boundary would either change a running turn's prompt or leave Main on the onboarding prompt.

### Main's prompt keeps identity and rules; specialist guidance lives in skills

- **What the prompt carries.** Identity files, language, safety, the short tool and reply rules, response synthesis, the teammate list, Guidance, user preferences and Pinned instructions, plus the fact that RushDino is driven through its CLI.
- **Operational guidance is loaded on demand.** Delegation and team management live in a skill; the prompt keeps a one-line pointer to it.

Why: kept in the prompt, the operational guidance costs several thousand tokens on every turn, and most turns never coordinate anything. The cost is one extra skill load on the turns that do.

## Where the code starts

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
