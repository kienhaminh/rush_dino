# Conversation and run schema

Messages, their search index and presentation, and run metadata. [Index](../schema.md).

## Write transactions

Message mutation transactions acquire the writer with `BEGIN IMMEDIATE` before preparing statements. FTS5 may read its shadow tables during statement preparation; a deferred transaction can create a read snapshot that cannot be upgraded after a concurrent commit. This applies to message persistence, turn completion, reset, conversation deletion and Project request admission.

## Messages

- [Session lineage](../../crates/common/migrations/20261006060000_session_lineage.sql): adds `conversations.parent_id`, `runtime_runs.parent_session_id` and `runtime_runs.parent_run_id`, each indexed.
- [History search](../../crates/common/migrations/20261006120000_history_search.sql): adds `messages_fts`, an external-content FTS5 index over `messages.content`, backfilling existing user and agent-session messages.
  - Insert, content-update and delete triggers maintain it in the transaction of the authoritative message. Conversation cascades remove indexed messages; rollbacks restore both.
  - Tool-call arguments, thinking and rich-content fields are not indexed.
  - Compaction preserves original user and internal-agent messages; `context_summary` and `context_start_id` select the compact working context. Explicit reset/delete still removes the source rows.
  - [conversation_history](../../crates/agent/src/tools/conversation_history.rs) owns scoped reads; the index itself grants no access.
- [Compact message payloads](../../crates/common/migrations/20261006143601_compact_message_payloads.sql): adds `messages.rich_content_encoding`.
  - `json` preserves legacy/independent rich content; `plain_text` and `markdown` reconstruct an exact single formatted-text block from `content`; `blocks` stores the block array while deriving its identical fallback from `content`.
  - The migration accepts only known root shapes and exact fallback equality, leaving unknown payloads unchanged. It frees pages for SQLite to reuse; it runs no blocking `VACUUM`, so an existing file need not shrink at once.
  - [conversation_storage.rs](../../crates/agent/src/conversation_storage.rs) encodes writes and restores the full public `RichContent` on reads. Missing rich content stays distinct from an empty block array. Writers changing content keep its presentation encoding/payload consistent.
- [History index writes](../../crates/common/migrations/20261006143602_history_index_writes.sql): skips FTS maintenance when both content and rowid are unchanged, and merges existing FTS segments once on upgrade. Edits, deletions and rollbacks keep the atomic trigger contract.
- [Panel interaction state](../../crates/common/migrations/20261016145000_panel_state.sql): `panel_states` stores the local operator's filter, sort and reviewed controls per message/panel/source hash, read and written by the authenticated panel API.
  - Writes compare an expected version; another client's change returns 409 rather than being overwritten. Message deletion cascades to its controls.
  - The immutable OpenUI document stays in `messages.rich_content`: a `json` payload keeps legacy formatted-text blocks and an `openuiPanels` extension. Current readers restore the typed block; older servers ignore the extension and decode the complete text fallback. The public HTTP/WS representation remains `type:openui` with a `panel` document.

## Runs

- [Selected run skills](../../crates/common/migrations/20261009100000_run_selected_skills.sql): adds `runtime_runs.selected_skills_json`, empty for existing runs. Main and Project request admission persist the selected `SKILL.md` instructions, path and SHA-256 hash with the run; execution reads that captured content, not a later edit. Public run snapshots expose name/path/hash only. Skill tool loads keep their own content and hash in tool traces.
- [Run summaries](../../crates/common/migrations/20261017090000_run_summaries.sql): adds the nullable `runtime_runs.summary`, exposed in run snapshots as `summary`. `POST /api/runs/:id/summary` titles a completed run once, in at most six words in the request's language, with a side model call (`run_title` purpose); later calls return the stored title. Dino's card asks for its three latest completed runs, so runs nobody views cost no call.
