# Database schema

The migrations in `crates/common/migrations/` are the schema; SQLx applies them in
timestamp order through [`db::open_and_migrate`](../crates/common/src/db.rs).

Successful context compaction or reset records its boundary time on the conversation so
idle maintenance cannot reuse a pre-compaction measurement after restart.

Tasks retain the validated origin conversation captured at admission, so asynchronous results return to the requesting conversation. User notification intents preserve channel provenance and delivery identity. Progress is separate from model history; outcome intents commit with their canonical transcript message. Delivery replays an eligible intent through the outbox rather than synthesizing notifications from historical transcripts. `telegram_outbox` pins each claimed message to its bot, destination, payload and transport. Bot API persists an unconfirmed claim before HTTP; only verified non-delivery requeues it (ADR 0091). MTProto persists a unique nonzero random ID per bot before its RPC, reuses it for retries and recovers interrupted sends on startup. Migration pins legacy rows to Bot API so a switch cannot replay their uncertain effects (ADR 0092).


## Rules

- Put each semantic change in a new `crates/common/migrations/<UTC YYYYMMDDHHMMSS>_description.sql`
  that owns its tables, indexes, triggers, views and seed rows. A merged migration
  stays byte-for-byte as it is.
- Start the file with a comment stating what it adds or drops and the contract it
  enforces; link the ADR when one made the decision.
- SQL sources must retain LF line endings on every platform; `.gitattributes`
  keeps checkout conversion from changing embedded migration checksums.
- SQLite owns durable run, policy, approval and delivery state. FTS indexes,
  rollups and other projections are derived and must stay rebuildable.
- A transaction that may write after it reads opens with `BEGIN IMMEDIATE`, in
  tests too. A deferred one fails with "database is locked" when another
  connection writes first; `busy_timeout` does not cover a lock upgrade.
- A database older than the baseline is backed up and rebuilt; an unknown newer
  version is refused, never reset. `crates/cli/tests/it/schema_baseline.rs`
  guards this.
