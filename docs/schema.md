# Database schema

The migrations in `crates/common/migrations/` are the schema; SQLx applies them in
timestamp order through [`db::open_and_migrate`](../crates/common/src/db.rs).

Automatic shell-review evidence and outcomes live in `shell_reviews`, independently
of lossy trace projections. Records are action-specific audit evidence, never reusable
execution grants; a pending or interrupted record carries no authorization.
Assessment JSON retains optional historical `signals.action_reference`,
`signals.reference_support` and `signals.reference_conflict` fields. Old records
remain readable; current provider responses must supply the action-reference
Choice, and the host derives target-comparison signals before authorization.
No saved assessment is replayed as a grant.

A recoverable turn stores one call chain in `turn_checkpoints`. Each suspended shell command is its own `approval_requests` row, so one sibling's approval does not replace another's. `shell_inflight` records a shell before it launches; a row still running after restart is an unknown outcome, not a second launch (ADR 0093).

Retiring `main_questions` preserves each existing question-derived Observation's full source
request in `evidence_json.legacyQuestion` for comprehension (ADR 0046). The migration temporarily
lifts and restores the update trigger in its transaction; Observation content and provenance
remain immutable. Unconverted question-log rows and the question checkpoint are discarded.

`runtime_runs.review_reference_json` holds a bounded, immutable reference window
captured in the direct operator run's admission transaction. It is private review
evidence, including an optional reference to the prior denied command, not another grant.
Neither the transcript nor the prior action is reconstructed after admission.
Legacy, relayed and other untrusted admissions leave
it null; review never reconstructs it from later or backdated transcript writes.
A snapshot containing recognized credentials is persisted only as an unavailable
marker, before any provider request.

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
- Two retired, uncommitted peer migrations are recognized only when already
  recorded with their original checksums. New databases do not run them; old
  peer tables and migration history remain untouched.
