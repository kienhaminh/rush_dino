# Prompt context and skills

A conversation's system prompt is an Epoch snapshot, refreshed at compaction, context reset, or an idle/Dreaming maintenance boundary for user conversations (Pinned instructions are the one exception), so the prefix stays cache-stable and a running turn never sees its instructions change. Skills are discovered live, and a skill selected for a run is frozen with that run.

## Prompts are Epoch snapshots refreshed at owner-controlled boundaries (ADR 0005, ADR 0023)

- A conversation captures its system prompt when its context starts and keeps it across turns and server restarts.
- Changes to instruction files, user preferences, skill and agent indexes, Dreamer Guidance items and Pinned instructions remain pending until compaction, context reset or automatic idle/Dreaming maintenance. The next turn uses the refreshed prompt; the current turn keeps its original one. Failed compaction keeps the existing prompt.
- Local user conversations automatically take pending prompt changes after operator inactivity (`prompt.pending_epoch_idle_minutes`, default five minutes; scan once a minute), and after a completed or skipped dream. A new server observes its own inactivity window before idle refresh. Active or waiting work, pending messages defer the switch. Agent-owned and frozen bindings stay with their execution owner. The runtime holds the conversation lane and rechecks eligibility in the transaction publishing the new binding; unchanged digests do not create another history entry. Stored messages and earlier trace Epochs stay intact.
- Automatic refresh resolves the current engine under the runtime's reload lock, including when an older engine started the dream. A reload cannot replace that engine while it builds and publishes the snapshot. Required context-store read failures defer refresh rather than persisting missing instructions; the next successful check retries.
- There is no product Apply now control. `POST /api/conversations/:id/refresh-prompt` remains an authenticated tooling endpoint, with owned-conversation admission and an atomic outcome/Epoch response. `GET` with `?pending=true` compares digests, caching only positive results for at most five seconds. Refresh invalidates cached results even when unchanged; a computation crossing an invalidation cannot repopulate the cache. Negative results are recomputed so new prompt inputs are detected without relying on write-path invalidation.
- The operator can also compact a session from the Context panel before the automatic threshold. Manual compaction summarizes the context the selected model would receive, keeps the latest exchange and the configured share of current history, and leaves the stored transcript intact. A running or queued turn blocks the operation; incoming turns wait until its summary, cursor and refreshed Epoch are saved together.
- Settings → General also owns running-turn compaction and the retained recent-context share. Running compaction defaults to strictly above 85% of the model context budget, retaining recent exchanges within 40% of that budget; idle/manual compaction uses the same retention ratio against current history capped by the model budget, always keeping the latest exchange. Retention must be positive, at most 95% and below the running threshold, which must be below 100%, to leave space for a summary and new work. Saving these ratios rebuilds the execution engine for subsequent turns and idle checks; interactive turns already in progress keep their original engine and settings. The idle enable switch governs only idle maintenance.
- Settings → General owns the system-wide idle compaction policy: enabled state, inactivity (1–10,080 minutes) and optional context threshold (0–99%, with zero disabling the occupancy gate). Defaults are enabled, 45 minutes and no minimum occupancy, so reusable idle contexts shrink even when usage is low. The root `auto_compaction` configuration takes precedence. Changes apply at the next automatic check without restarting; admitted compactions keep their settings.
- Idle maintenance considers persisted reusable model contexts across local Main and agent sessions. Inbox task transcripts are execution evidence, not reusable idle contexts; their active loops retain their normal compaction and frozen recovery contracts. It uses the latest measured model window, including successful primary-call trace measurements for owners without usage rollups, and resolves that model against its execution profile. The recorded execution profile takes priority, followed by the operator's selected matching provider; absent both, only a single unambiguous matching profile is used. Maintenance never chooses arbitrarily between accounts or endpoints. Missing measurements or an unavailable matching provider postpone maintenance. One-shot sessions with no older exchange have nothing to compact. The server scans once a minute.
- Nonterminal runs, pending inbox messages block idle maintenance. Reusable context owners and maintenance share a runtime-owned context lock across engine reloads; lossy trace status is never an execution lock. The runtime rechecks eligibility transactionally before publishing the summary and cursor; a new incoming message prevents a stale summary from being published. Interactive chats refresh their Operator Epoch at this boundary. Agent-owned and frozen Epochs remain bound to their owner's snapshot; maintenance never replaces them with a generic Operator prompt. Their execution owners retain control of prompt refresh and recovery. Stored transcripts stay intact; maintenance does not revive retired coordination.
- Successful manual and idle compactions and context resets consume older measurements durably across restarts. The Context panel waits for the next measured reply instead of showing pre-compaction occupancy as current.
- No per-turn contract check rebinds a bound prompt: when RushDino's own prompt text changes, a user conversation takes it up at its next compaction, reset or idle/Dreaming maintenance boundary (ADR 0042).
- Exception: Pinned instructions (ADR 0035) reach the current Main conversation at once as a context message outside the cache-stable prefix, and the Epoch at its next refresh.
- Starting a conversation, resetting its context or explicitly switching its provider or model loads the current files. Automatic per-run model selection preserves the Epoch and context (ADR 0103). Main loads `AGENTS.md` (or the onboarding `BOOTSTRAP.md`), `SOUL.md`, `IDENTITY.md` and `USER.md`.
- `MEMORY.md` and daily notes are read from their current contents through memory tools, independently of prompt refresh.
- Snapshots serve tracing and Dreaming evidence; they do not model provider cache lifetime. The operator can see when the current prompt differs from the bound snapshot, with pending changes waiting for the boundary. Contents and ordering are deterministic so the prefix is identical between turns.

Why: stable contents preserve the cached system prefix between turns. Automatic maintenance adopts pending instructions without an operator remembering to apply them, while active work keeps its admitted snapshot. Provider cache policies can still affect reuse independently.

## Memory loads passively, with a recall hint (ADR 0051)

- Nothing from Memory is imported into a turn up front. Identity files (`AGENTS.md`, `SOUL.md`, `IDENTITY.md`, `USER.md`) stay in the prompt: they are standing instructions, not recall.
- Right after the user's message, a cheap lexical pass (no model call, no folder rescan) looks for the one most related Memory item (a distilled record, else a memory-file line). Only one that shares at least two of the message's significant words counts.
- When something counts, a short recall hint (each item cut to 160 characters, with where it lives and the `rushdino memory search` or `read` command to follow) goes at the tail of the context, just before the user's message, which stays last so the model answers the user. The hint is ephemeral: it is never saved and never reaches a later turn. The agent searches and reads further itself if the request needs it.

Why: importing the top Memory snippets and graph facts on every turn spent tokens on material most turns never used, and presented it as if read and confirmed. A pointer costs a few dozen tokens, keeps the agent aware of what exists, and leaves the reading, and the judgment of what applies, to the agent. Rejected: a model call to pick or summarize candidates (latency and cost on every message). Accepted cost: lexical matching misses paraphrases.

## Retired decisions (ADR 0102)

Retired by ADR 0102, removed with no replacement in the core: Knowledge search (ADR 0052), Project context in Epoch prompts (ADR 0023, 0005, the refresh boundaries above stay), Specs (ADR 0008), Library search (ADR 0009), the Library outline (ADR 0011) and the post-turn fact queue (ADR 0071).

## Skills are run-scoped and discovered live (ADR 0027)

- Skill selection is structured run input. Admission validates that each selected skill is installed and enabled; a malformed, missing or disabled selection fails with a clear error rather than being silently dropped. Skill counts and file sizes are bounded.
- Each run retains the exact loaded `SKILL.md` with its source path and hash, and executes on that snapshot even if the file changes while queued. Selection does not change the conversation's Epoch; the skill body is injected into that run only. Run records expose skill provenance without duplicating instruction bodies.
- Agents discover skills through live lexical name and description search and explicitly load what is relevant. Search and load read the installed files, not a catalog frozen in the Epoch. Loaded results stay in the run's tool trace; a later explicit load can get a newer version. Resource files a skill references are read through scoped file tools and are not frozen with it.
- Selecting or loading a skill never registers or authorizes tools. Disabled skills and tools and agent allowlists remain authoritative.
- Sessions without discovery tools keep the static skill index in the Epoch. Sessions with discovery load it on demand (ADR 0043).

Why: a frozen catalog in the Epoch goes stale until the next compaction, while a run must execute exactly what was admitted. Lexical search avoids a graph service or model-backed ranker.

## The context budget follows the model, capped at 272k (ADR 0040)

- A turn's context budget is the running model's catalog context window, never above `agent.max_context_tokens` (default 272,000). A model with a smaller window uses its window; a larger or uncatalogued model uses the cap. Compaction and the context meter use the same budget.

Why: one fixed budget compacted large-window models far too early and let small-window models overflow. The cap keeps prompt cost and latency bounded on very large windows.

## Core prompt files are bounded, and onboarding ends at an Epoch boundary (ADR 0041)

- `AGENTS.md` and `BOOTSTRAP.md` carry at most 8,000 characters into Main's prompt, `SOUL.md` and `USER.md` 4,000, `IDENTITY.md` 2,000. Saving a longer file through RushDino is refused with both sizes; a file edited longer outside RushDino reaches the prompt cut and marked.
- `BOOTSTRAP.md` leads the prompt until `IDENTITY.md` differs from its template. The switch to `AGENTS.md`, and the deletion of `BOOTSTRAP.md`, happen only when a new Epoch is frozen (a conversation's first turn, a compaction, a reset, or idle/Dreaming maintenance), so a running turn's prompt never changes.

Why: unbounded hand-written files grew every request, and the old rule deleted `BOOTSTRAP.md` only on a path that no longer exists, leaving Main's chat on the onboarding prompt.

## A bound prompt changes only at an owner-controlled boundary (ADR 0042)

- Once a conversation is bound to an Epoch, nothing rebinds it before its next successful compaction, reset or eligible idle/Dreaming maintenance boundary: no per-turn checks for missing prompt sections or retired wording. Historical coordinator snapshots remain evidence, not sessions resumed after removal (ADR 0102).

Why: the contract checks multiplied with every prompt change, each a hidden rebind that broke the cache and made prompt behavior hard to predict. Long-lived conversations adopt instructions at defined maintenance boundaries, not arbitrary turn-time checks.

## Main's prompt keeps identity and rules; specialist guidance lives in skills (ADR 0043)

- Main's system prompt carries its identity files, language, safety, the short tool and reply rules, response synthesis, the teammate list, Guidance, user preferences and Pinned instructions. It also says that RushDino is driven with the `rushdino` CLI (ADR 0045).
- Delegation and team management (the `team-coordination` skill) is loaded on demand; the prompt keeps a one-line pointer to it.

Why: the operational guidance cost several thousand tokens on every turn, most of which never coordinate anything. The cost is one extra `skill_load` call on turns that do.
