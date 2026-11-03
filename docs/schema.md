# Database schema

The migrations in `crates/common/migrations/` are the schema; SQLx applies them in
timestamp order through [`db::open_and_migrate`](../crates/common/src/db.rs).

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
