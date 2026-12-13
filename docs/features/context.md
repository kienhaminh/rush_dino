---
title: "Context"
description: "What goes into a prompt, when it changes, and how skills are loaded."
---

<Info>**Status:** Built. The recall hint uses SQLite FTS5 BM25 keyword ranking rather than semantic similarity; see Memory read on every chat turn in [tech debt](../tech-debt.md).</Info>

## Rules

### Live deterministic system prompt

- Workspace turns offer two computer tools, `bash` and `read`. Their server actions share the existing workspace. Outside chats receive a filtered list based on the current sender and receipt. When an authenticated group request can use the shell, its Git guidance travels with that tool. Channel and other domain tools retain their own visibility rules. Fixed review scopes retain their explicit tool lists.

Main and peers share one system prompt assembled from the current SQLite bot definition and the context allowed for that turn. Editing a bot, skill, pin or guidance affects later turns. Admitted runs retain their inputs.

- **Core rules** cover language, audience, scope, verification, blocked work, credentials and the meaning of message timestamps. The request determines the deliverable and format. The bot chooses the method.
- **Tools** describe their actions and arguments in their schemas. Only active tools contribute additional guides, such as Git safety. The runtime enforces permissions and limits.
- **Bot context** includes identity, temperament, rules, self notes, assigned skills, eligible peers, workspace, applicable guidance, pins and preferences. Bots without skill discovery can receive a skill index. A selected run skill carries its admitted text.
- **Delivery** adds the relevant surface hint. Desktop supports Markdown. Telegram uses an exact `[NO_REPLY]` signal to suppress an unnecessary post. Structured jobs retain their own output contracts.
- **Cache stability** depends on sorting tools, skills and peers by name and keeping changing input out of the system prefix. Recent task logs, when supplied, travel with the incoming inbox message. Compaction leaves the stored transcript intact.

Repository instructions arrive separately through [repository context](tools-and-commands.md#repository-context). RushDino does not seed legacy Markdown persona files.

### Cross-turn prompt caching

- **Stable prefix before the latest user message.**
  - Turn timestamps (`[sent <local-rfc3339> | <timezone> | request <id>]` for admitted messages) are stamped deterministically from each user message's persisted `created_at` onto outgoing model requests without mutating the stored display text in SQLite and without injecting an ephemeral clock message that disappears on the next turn.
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

### Unified multi-turn context window

- **Persistent history across turns for all bots.** Both `main` and peer bots retain multi-turn conversation history in SQLite, keep rolling `cache_breakpoint` hints on the latest persisted message, pass `prompt_cache_key = conversation_id`, and run the same automatic `85% -> 40%` compaction policy.

### Compaction

- **Contract-preserving summary.** Compaction summaries preserve active constraints and task boundaries, verified facts with exact paths or IDs (never promoting unverified claims), pending or unverified work, operator decisions and refusals (as reference only), active files/artifacts/processes, and the next concrete step.

Why: free-form summaries drop boundaries and blur verified evidence with unconfirmed assumptions across long runs.

## Code

| Path | Holds |
| --- | --- |
| `crates/agent/src/system_prompt.rs` | Assembly of the flat system prompt |
| `crates/agent/src/reply_surface.rs` | Delivery hints for desktop and paired Telegram replies |
| `crates/agent/src/engine/bootstrap.rs` | Engine bootstrap and live prompt context wiring |
| `crates/agent/src/runtime_context.rs` | Explicit `ToolExecutionContext` scope and deterministic user-turn `[sent ...]` timestamp formatting |
| `crates/agent/src/prompt_cache.rs` | Per-request `prompt_cache_key` and timestamp stamping |
| `crates/agent/src/compaction.rs` | Context compaction |
| `crates/agent/src/idle_compaction.rs` | Idle maintenance eligibility |
| `crates/agent/src/recall_hint.rs` | The recall hint |
| `crates/agent/src/skill_manager.rs` | Installed skills |
| `crates/common/src/skills` | The bundled skills |
| `crates/providers/src/catalog/` | Model context windows and the 272k cap |
