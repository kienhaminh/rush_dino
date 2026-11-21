# Database schema

The migrations in `crates/common/migrations/` are the schema; SQLx applies them in
timestamp order through [`db::open_and_migrate`](../crates/common/src/db.rs).

Automatic shell-review evidence and outcomes live in `shell_reviews`, independently
of lossy trace projections. Records are action-specific audit evidence, never reusable
execution grants; a pending or interrupted record carries no authorization.
Old assessments may carry `signals.action_reference`, `signals.reference_support` and
`signals.reference_conflict`; readers ignore them.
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
Legacy and other untrusted admissions leave
it null; review never reconstructs it from later or backdated transcript writes.
A snapshot containing recognized credentials is persisted only as an unavailable
marker, before any provider request.

Successful context compaction or reset records its boundary time on the conversation so
idle maintenance cannot reuse a pre-compaction measurement after restart.

User notification intents (`send_user` progress) stay separate from model history; outcome intents commit with their canonical transcript message.

Main Steering requests retain their request identity and canonical user message in
`run_steering`, including after the run ends so uncertain delivery can be retried
without duplicating a message. Admission and the run's closing barrier use the
same SQLite writer transaction boundary (ADR 0010).

The display feed journals identifiers, never transcript bodies, in
`conversation_changes`. Source mutations and invalidations commit together;
`conversation_change_meta` retains the head and pruning floor independently of
the bounded journal. `conversation_feed_generations` changes inside reset's
transaction, including an empty reset, so old update and history cursors cannot
silently resume across it (ADR 0031).

`messages.anthropic_content` retains ordered opaque provider response blocks for native
tool-round replay, independently of display text and tool dispatch metadata (ADR 0081).
Legacy rows remain null; signatures cannot be reconstructed from thinking summaries.

`run_model_selections` freezes opt-in Auto's policy, profile/auth, candidate pairs and concrete baseline at admission. Its immutable final decision records the applied pair, fallback reason, elapsed time and bounded redacted decision evidence. Finalization updates `runtime_runs.model` in the same transaction while the run is active. Off, explicit and non-Main admissions have no row. Reset deletes these records with their runs (ADR 0103).

`space_migrations` records each migration a Space applied, with its checksum, and
`space_objects` every table, index, trigger or view it created. Uninstalling a Space drops
exactly those objects and its rows, so the schema returns to what it was before install.
A Space's own migrations run through this ledger, never through `_sqlx_migrations`.

## Rules

- Put each semantic change in a new `crates/common/migrations/<UTC YYYYMMDDHHMMSS>_description.sql`
  that owns its tables, indexes, triggers, views and seed rows. A merged migration
  stays byte-for-byte as it is.
- Start the file with a comment stating what it adds or drops and the contract it
  enforces; link the ADR when one made the decision.
- SQL sources must retain LF line endings on every platform; `.gitattributes`
  keeps checkout conversion from changing embedded migration checksums.
- SQLite owns durable run, policy and approval state. FTS indexes,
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
