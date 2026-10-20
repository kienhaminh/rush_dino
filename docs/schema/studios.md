# Studio schema

[Index](../schema.md). Studio storage is files, not tables: bundles under `studios/<id>/revisions/<n>/` and app data under `studios/<id>/data/` (at most 8 MiB per Studio) in the RushDino home, removed with the Studio (ADR 0035).

- [Studios](../../crates/common/migrations/20261018120000_studios.sql): `studios` holds each Studio's active revision and the network permissions the operator approved, which only grow. `studio_revisions` records every published bundle with its status (`ready`, `awaiting_approval`, `rejected`), manifest, permissions, hash, size, author and decision. Deleting a Studio cascades to its revisions and removes its directory. Owners: [studios](../../crates/agent/src/studios), [studios.rs](../../crates/server/src/routes/studios.rs) (the authenticated Studios API and its frame route).
- [Studio sessions](../../crates/common/migrations/20261018130000_studio_sessions.sql): `studio_sessions` maps each Studio and Project pair, or a Studio bound to no Project, to its own `conversations` row (`kind='user'`, `source='studio'`, `project_id` of the pair).
  - Two partial unique indexes keep one session per pair, because SQLite does not dedupe `NULL` project ids in a composite key.
  - The row holds the bounded state summary the app last published (`state_json`, at most 16 KiB) and the revision that published it.
  - Deleting the Studio or the Project removes the session row; the conversation stays as history.
  - Owners: [bridge.rs](../../crates/agent/src/studios/bridge.rs) (the Studio bridge API and the `studio_action` tool), [studios.rs](../../crates/server/src/routes/studios.rs).
