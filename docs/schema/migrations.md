# Migration machinery

[Index](../schema.md).

## Baseline test

[`schema_baseline`](../../crates/cli/tests/it/schema_baseline.rs) exercises fresh creation, reopen, completion of a partial baseline, legacy backup and refusal of a newer schema through the recovery CLI. It writes repeatable evidence to `target/tmp/schema_baseline.json`.

## Historical checksum compatibility

A local pre-commit application of `20261007090000_shared_project_agent_sessions.sql` contained one additional trailing LF. Its SHA384 checksum is `5b7ebf23038922843de0a3f4ddf984cabb5bc24b3a54dba7e0e9ca90b28a8a58d6969a295b497a8e77dbbfc327190a26`. The migration owner reconstructs those exact historical bytes only when this version already has that recorded checksum and the reconstructed checksum matches. It runs normal SQLx validation with the historical SQL/checksum pair; migration files and database metadata stay unchanged. Fresh databases use canonical migrations. Other whitespace variants, SQL edits, dirty migrations and unknown versions keep normal refusal behavior.
