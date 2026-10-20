# Workflow schema

Workflows, Tasks and their phases. Baseline tables are in the [index](../schema.md); runnable environments are in [environments.md](environments.md).

## Workflows

- [Workflow names](../../crates/common/migrations/20261006043000_workflow_names.sql): preserves existing execution records while updating Workflow identifiers and persisted dispatch metadata.
- [Workflow templates](../../crates/common/migrations/20261007130002_workflow_templates.sql): adds `workflow_templates`, immutable `workflow_template_versions`, `workflow_template_call_receipts` and `workflow_template_run_bindings`. Scoped save receipts reject changed retry payloads; run bindings retain the selected version across crash recovery. [workflow_templates.rs](../../crates/server/src/orchestration/workflow_templates.rs) owns reads and writes.
- [Retire graph v2 and v3](../../crates/common/migrations/20261019090000_retire_graph_v2_v3.sql): data-only ([ADR 0036](../adr/0036-retire-graph-schema-v2-v3.md)).
  - A non-terminal Workflow whose current revision has `schemaVersion` 2 or 3 becomes `failed` with reason `graph_schema_retired`, bumps `work_version` and `event_cursor`, clears `paused_at` and gets a `workflow_state` event; its `running` or `unknown` attempts become `failed` with the same error.
  - An enabled `cron_jobs` row whose source Workflow is version 2 or 3 is disabled with a `last_error`.
  - Revisions, template versions, attempts and events stay as immutable history.

### Deletion

No migration. Operator deletion is version-checked and records a `deleted` tombstone in `works.reason`; idle drafts become cancelled. Only idle drafts and terminal Workflows with no running/unknown attempts can be deleted; executions bound to Task phases cannot. The same transaction removes `project_workflows` and `work_project_context` bindings. Workflow reads, lists and command replay exclude tombstones. Revisions, attempts, receipts and events remain for audit; chat messages and files created by steps are not deleted.

## Script attempts

- [Validated script workflow attempts](../../crates/common/migrations/20261015090000_script_workflow_attempts.sql): adds `workflow_attempts.node_validation_json`, each Script node's validator report beside the exact candidate output. The store releases a Script output to dependent nodes only after checking the persisted report against that candidate.
- [Workflow script bindings](../../crates/common/migrations/20261015090100_workflow_script_bindings.sql): pins each attempt/stage to an internal command Task, immutable source/input digests, stable request identity, child execution and durable outcome. Unknown effects are reconciled rather than replayed.
- [Script Workflow catalog and batches](../../crates/common/migrations/20261015090200_script_workflow_catalog.sql): adds Task selection policy, immutable version approvals, adaptive batches within a phase, and durable PM planning calls. Existing process revisions retain legacy behavior.

## Tasks and phases

- [Workflow phase processes](../../crates/common/migrations/20261014013000_process_definitions.sql): `process_definitions` points to the current owner-scoped version; append-only `process_revisions` stores each complete definition. [process.rs](../../crates/server/src/orchestration/process.rs) validates readable phase guidance, completion criteria and node limits. Updates compare versions in one write transaction. Seeded guides have no fixed nodes; disabling a guide prevents new selection, while existing phases retain their captured definitions.
- [Task processing](../../crates/common/migrations/20261014013100_tasks.sql): adds `tasks`, `task_command_receipts`, `task_phases` and `task_planner_calls`.
  - A Task stores the request, original completion criteria, Project and lifecycle. Command identities reject changed replay payloads.
  - Phase rows freeze the selected process revision, available catalog, planner input, generated graph and child execution identity.
  - Planner calls persist before model dispatch. Interrupted calls require an explicit resume; recovery does not silently repeat them.
  - The controller runs generated graphs through the existing dispatcher, with a phase limit. Completion requires exact source quotes from verified child executions for each original Task criterion.
  - Cancellation and graph admission share the SQLite writer transaction, so cancelled Tasks cannot start a later phase. Bound executions cannot be revised or deleted, preserving their evidence.
  - Active Tasks prevent Project deletion; terminal Tasks retain the historical Project identifier after deletion.

## Budgets (removed)

Nothing caps Workflow cost; it is summed from `trace_spans` (ADR 0033).

- [Task USD budget](../../crates/common/migrations/20261016090000_task_budget_usd.sql): added the optional `tasks.budget_usd`, which let the spend ledger deny a priced call once the Task's planner calls and the Workflows of its phases and batches would exceed it (ADR 0030). A Workflow's own budget was `max_cost_usd` in `works.budget_limits_json`.
- [Remove USD budgets](../../crates/common/migrations/20261016120000_remove_usd_budgets.sql): drops `tasks.budget_usd` and removes `max_cost_usd` from stored `works.budget_limits_json` snapshots (ADR 0031). Priced calls were still metered in `spend_ledger` and only the daily caps denied.
- [Remove resource budgets](../../crates/common/migrations/20261016130000_remove_resource_budgets.sql): drops `spend_ledger`, `project_limits` and `work_budget_ledger` with their indexes and triggers (ADR 0033). `workflow_attempts` and its child `workflow_script_bindings` are rebuilt without the attempt-to-reservation foreign key; rows, indexes and triggers are preserved. `works.budget_limits_json` keeps its name and holds the Workflow limits snapshot; old snapshots with removed keys still decode. The attempt limit counts `workflow_attempts`.
