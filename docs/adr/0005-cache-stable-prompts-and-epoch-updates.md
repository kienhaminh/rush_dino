# Prompt files refresh after compaction

Status: accepted

A conversation captures its system prompt when its context starts and keeps it across turns and server restarts. Changes to instruction files, user preferences, skill and agent indexes, Project context and learning guidance are applied after a turn successfully compacts its history or resets its context. The refreshed prompt is used by the next turn; the current turn keeps its original instructions. Failed compaction keeps the existing prompt. Project context is composed from Project instructions and approved Spec criteria plus changed sections; ordinary Library Documents are not automatically injected (ADR 0023).

Starting a conversation, resetting its context or switching its provider/model loads the current files. Main loads `AGENTS.md` (or the onboarding `BOOTSTRAP.md`), `SOUL.md`, `IDENTITY.md` and `USER.md`. `MEMORY.md` and daily notes are retrieved from their current contents through memory tools and relevant-memory selection, independently of prompt refresh.

Snapshot records support tracing, learning evidence, experiments and Workflow runs. They do not infer provider cache lifetime or distinguish who edited a file. `pendingChanges` reports that the current prompt differs from the bound snapshot; the changes wait for compaction or a new context. It is separate from document selection and injection.

Stable file contents and deterministic ordering preserve the system prefix between turns. Prompt changes are applied alongside the already-changing compacted history. Tool discovery and provider cache policies can still affect cache reuse independently.
