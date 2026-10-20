# Runnable environment schema

[Index](../schema.md). [environments](../../crates/server/src/environments) owns reads and writes; `/api/environments`, `rushdino env`, startup recovery, the expiry collector, the v3 `environment.*` Workflow functions and the v4 `environment.*` commands use them.

- [Workflow environments](../../crates/common/migrations/20261018160000_workflow_environments.sql): `workflow_environments` and `workflow_environment_services`.
  - `workflow_environments` holds each runnable environment: Project, source folder, repository, worktree path, branch, base commit, declaration hash, resolved `shared`/`dedicated` proxy and lifecycle state.
  - `workflow_environment_services` holds one row per declared service with its port, state and the Supervisor `domain_label` and `execution_id` of its current or last launch, cascading on environment deletion. Rows stay after a stop, so a restarted server stops what a crash left running and still finds the service log.
  - When a Workflow node creates an environment, `task_id`, `phase_id`, `workflow_id` and `node_id` name its owner and `UNIQUE (workflow_id, node_id)` makes a retried node reuse it. `candidate_commit` is the worktree HEAD its services started from; `expires_at`, set when a Workflow releases it, lets the collector remove it.
  - `data_strategy` records the declaration's `[data] strategy` (`none`, `sqlite-copy`, `postgres-template`); `data_ref` is the worktree-relative SQLite file or the `rushdino_env_<id>` Postgres database. `data_ref` is written before the database is created, so removal also drops a half-made one.
  - They replace the phase 0 JSON manifests under `<data_dir>/environments/<id>/state.json`, which are not imported.
- [Environment handoff](../../crates/common/migrations/20261018170000_environment_handoff.sql): rebuilds both tables (SQLite cannot widen a CHECK); data and indexes are copied.
  - Adds the final states `handed_off` (merged into its base) and `discarded`.
  - `base_ref`: the branch a merge or pull request targets: the requested base, else the branch checked out at creation, NULL for a detached HEAD.
  - `pr_url`: the draft pull request opened from the branch, also recorded by `environment.release`.
  - A final environment keeps its row without worktree or database, with `expires_at` 30 days out, so the Task still shows how it ended. A retried Workflow node that finds one sets its `node_id` to NULL and creates a new environment.
