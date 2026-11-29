---
title: "Schema"
---

The migrations in `crates/common/migrations/` are the schema; SQLx applies them in
timestamp order through `crates/common/src/db.rs`. The history starts at one baseline,
`20261129000000_initial.sql`, which holds every table, index, view and trigger and the rows a
new database starts with; later changes follow it as new migrations.

`crates/common/migrations_legacy/` is the incremental history the baseline replaced, kept
frozen. A database still on it (every release up to v0.1.3, and development databases) runs
the rest of that history in place, with its data, then has its legacy rows in
`_sqlx_migrations` replaced by the baseline row; it ends on exactly the baseline schema. A development database that
recorded `bot_seat_notes_self_source` under the baseline's version forgets that row first; that
migration now follows the baseline as `20261129060000` and runs again, keeping the notes.

The legacy history once removed Telegram (`20261113150000_drop_telegram.sql`) before Telegram
returned per bot. An upgrade carries the v0.1.3 Telegram setup across that removal instead of
losing it: the old private Telegram chats stay, with their messages, as archived conversations
with source `telegram`; Main gets a `bot_telegram_connections` row paired to the operator's newest
private chat on the last connected token, with its polling cursor; and the old single
`telegram_bot_token` in `credentials.toml` becomes Main's entry under `[telegram_bot_tokens]`
(an entry already set for Main wins). Group chats, with their conversations and messages, the
outbox and update logs are removed with the old tables.

Automatic shell-review evidence and outcomes live in `shell_reviews`, independently
of lossy trace projections. Records are action-specific audit evidence, never reusable
execution grants; a pending or interrupted record carries no authorization.
No saved assessment is replayed as a grant.

A recoverable turn stores one call chain in `turn_checkpoints`. Each suspended shell command is its own `approval_requests` row, so one sibling's approval does not replace another's. `shell_inflight` records a shell before it launches; a row still running after restart is an unknown outcome, not a second launch.

`runtime_runs.review_reference_json` holds a bounded, immutable reference window
captured in the direct operator run's admission transaction. It is private review
evidence, including an optional reference to the prior denied command, not another grant.
Neither the transcript nor the prior action is reconstructed after admission.
Untrusted admissions leave it null; review never reconstructs it from later or backdated transcript writes.
A snapshot containing recognized credentials is persisted only as an unavailable
marker, before any provider request.

Successful context compaction or reset records its boundary time on the conversation so
idle maintenance cannot reuse a pre-compaction measurement after restart.

User notification intents (`send_user` progress) stay separate from model history; outcome intents commit with their canonical transcript message.

Main Steering requests retain their request identity and canonical user message in
`run_steering`, including after the run ends so uncertain delivery can be retried
without duplicating a message. Admission and the run's closing barrier use the
same SQLite writer transaction boundary.

The display feed journals identifiers, never transcript bodies, in
`conversation_changes`. Source mutations and invalidations commit together;
`conversation_change_meta` retains the head and pruning floor independently of
the bounded journal. `conversation_feed_generations` changes inside reset's
transaction, including an empty reset, so old update and history cursors cannot
silently resume across it.

`messages.anthropic_content` retains ordered opaque provider response blocks for native
tool-round replay, independently of display text and tool dispatch metadata.
A row stored without native blocks is null; signatures cannot be reconstructed from thinking summaries.

`bots` stores every bot definition in SQLite (`id`, `display_name`, `description`, `system_prompt`, self-declared `rules`, `owns`, `anti_jobs`, `oversight`, `proof_requirements`, tools, skills, `avatar_json`, `profile_id`, `model`, `model_tier`, `effort`, `inbox_enabled`, `space_id`, `is_space_lead`), including the primary `main` (`Dino`) bot row alongside peer bots. Recurring loops (`agent_loops` with `timezone` and `quiet_if_empty`), loop execution history (`agent_loop_runs`), loop-linked inbox messages (`agent_messages.loop_id`), and Kanban board tasks (`bot_tasks`) live in SQLite alongside `bots`. A bot's seat notes are `bot_seat_notes` rows, one per save (`bot_id`, `version`, `text`, `source`), the newest being the live text; its task log is `bot_task_log` rows (`bot_id`, `mission_id`, `build_project_id`, `task`, `outcome`). `derived_records.memory_scope` (`general`, `project:<id>`, `bot:<id>`) is the scope a record is recalled in, apart from `scope`, the dream partition. `mission_folders.build_project_id` is the Build project a pinned mission works on.

`bot_telegram_connections` stores per-bot Telegram connection metadata, one-time pairing codes and expiry, the paired operator `allowed_chat_id`, and the long-polling cursor `last_update_id`, foreign-keyed `ON DELETE CASCADE` to `bots(id)`. Telegram BotFather tokens stay exclusively in owner-only `credentials.toml`, never in SQLite.

`channels` stores each outside chat a bot account sees (`platform`, `external_chat_id`, `external_thread_id`, `kind`, `title`, `state`, `notes`, and the Main conversation `channel-<id>`), unique per platform, chat and topic. `channel_seats` holds one row per bot seated in a channel (`role` `lead`, `member` or `observer`, at most one lead), `channel_participants` the operator-set role of a platform user (`operator`, `staff`, `customer`, `blocked`), and `channel_messages` every incoming and outgoing channel message (`direction`, `platform_message_id`, sender, `bot_id`, `text`, delivery `state` and `error`, and the inbox message or notification it came from), unique per channel, direction and platform message id. `agent_messages.channel_card` carries the server-built channel card of a channel turn. Seats and messages cascade with their channel and bot.

`space_migrations` records each migration a Space applied, with its checksum, and
`space_objects` every table, index, trigger or view it created. Uninstalling a Space drops
exactly those objects and its rows, so the schema returns to what it was before install.
A Space's own migrations run through this ledger, never through `_sqlx_migrations`.

## Rules

- Put each semantic change in a new `crates/common/migrations/<UTC YYYYMMDDHHMMSS>_description.sql`
  that owns its tables, indexes, triggers, views and seed rows. A merged migration
  stays byte-for-byte as it is.
- Start the file with a comment stating what it adds or drops and the contract it
  enforces; link the feature page whose rule it enforces.
- SQL sources must retain LF line endings on every platform; `.gitattributes`
  keeps checkout conversion from changing embedded migration checksums.
- SQLite owns durable run, policy and approval state. FTS indexes,
  rollups and other projections are derived and must stay rebuildable.
- A transaction that may write after it reads opens with `BEGIN IMMEDIATE`, in
  tests too. A deferred one fails with "database is locked" when another
  connection writes first; `busy_timeout` does not cover a lock upgrade.
- Never add to or edit `migrations_legacy/`; a schema change is a new file in `migrations/`.
- A user's database is upgraded, never reset. Only one older than the legacy history itself
  (before `20261005151800`) or without migration tracking is backed up to
  `data.db.pre-baseline-<timestamp>` and rebuilt; an unknown newer version is refused, never
  reset. `crates/common/src/db_tests.rs` guards this, including a v0.1.3 database.
