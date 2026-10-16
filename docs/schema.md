# Database schema

The shared SQLite baseline contains 100 application tables in 20 feature migrations. Forward migrations rename Workflow metadata, remove Library pinning, add a derived message search index, compact message presentation payloads and remove the resource-budget tables; the current schema has 112 application tables, excluding SQLite-managed FTS shadow tables. SQLx applies the flat migration directory in timestamp order. Each file owns the feature's tables, indexes, triggers, views and seed rows.

[`db::open_and_migrate`](../crates/common/src/db.rs) creates or resumes the baseline. Databases older than its first version are backed up and rebuilt; unknown versions at or after it fail validation without a reset.

| Feature migration | Tables | Production owners |
| --- | --- | --- |
| [projects](../crates/common/migrations/20261005151800_projects.sql) | `projects`, `project_folders`, ~~`project_limits`~~ (dropped) | [projects.rs](../crates/server/src/routes/projects.rs) |
| [conversations](../crates/common/migrations/20261005151801_conversations.sql) | `conversations`, `messages` | [conversation.rs](../crates/agent/src/conversation.rs), [conversations.rs](../crates/server/src/routes/conversations.rs) |
| [runtime](../crates/common/migrations/20261005151802_runtime.sql) | `runtime_runs`, `runtime_run_events`, `runtime_logs`, `runtime_run_projects` | [store.rs](../crates/agent/src/runtime/store.rs), [runtime_log_store.rs](../crates/server/src/runtime_log_store.rs) |
| [collaboration](../crates/common/migrations/20261005151803_collaboration.sql) | `agent_messages`, `project_pm`, `project_team_members`, `project_requests`, `project_result_messages` | [project_requests.rs](../crates/agent/src/project_requests.rs), [project_team.rs](../crates/agent/src/project_team.rs), [inbox_dispatcher.rs](../crates/agent/src/inbox_dispatcher.rs) |
| [scheduling](../crates/common/migrations/20261005151804_scheduling.sql) | `cron_jobs`, `cron_job_runs` | [cron_manager.rs](../crates/agent/src/cron_manager.rs), [cron_runtime.rs](../crates/server/src/cron_runtime.rs) |
| [operator_controls](../crates/common/migrations/20261005151805_operator_controls.sql) | `kill_switch`, `auto_pause` | [kill_switch.rs](../crates/agent/src/safety/kill_switch.rs), [auto_pause.rs](../crates/agent/src/safety/auto_pause.rs) |
| [prompt_epochs](../crates/common/migrations/20261005151806_prompt_epochs.sql) | `prompt_epochs`, `conversation_epochs`, `conversation_epoch_history`, `workflow_run_epochs`, `epoch_retention_state` | [store.rs](../crates/agent/src/epoch/store.rs), [retention.rs](../crates/agent/src/epoch/retention.rs) |
| [workflows](../crates/common/migrations/20261005151807_plans.sql) | `operator`, `works`, `work_command_receipts`, `work_events`, ~~`work_budget_ledger`~~ (dropped), `workflow_revisions`, `workflow_attempts`, `workflow_result_messages`, `project_workflows`, `work_project_context` | [orchestration.rs](../crates/server/src/orchestration.rs), [workflow_store](../crates/server/src/orchestration/workflow_store) |
| [usage](../crates/common/migrations/20261005151808_usage.sql) | `usage_metrics`, ~~`spend_ledger`~~ (dropped), `service_usage`, `subscription_quota_cache` | [usage_metrics_store.rs](../crates/agent/src/usage_metrics_store.rs), [service_usage.rs](../crates/common/src/service_usage.rs), [metrics_subscriptions.rs](../crates/server/src/routes/metrics_subscriptions.rs) |
| [observability](../crates/common/migrations/20261005151809_observability.sql) | `trace_spans`, `trace_message_links`, `trace_daily_aggregates`, `trace_purpose_rollups`, `tool_logs`, `tool_invocations` | [tracing](../crates/agent/src/tracing), [tool_call_metrics.rs](../crates/agent/src/tool_call_metrics.rs), [conversation.rs](../crates/agent/src/conversation.rs), [metrics.rs](../crates/server/src/routes/metrics.rs) |
| [experiments](../crates/common/migrations/20261005151810_experiments.sql) | `experiments`, `variants`, `experiment_variants`, `experiment_inputs`, `trials`, `trial_web_cache`, `trial_applies`, `trial_verdicts`, `trial_judgements`, `variant_promotions` | [experiments](../crates/agent/src/experiments), [engine_trials.rs](../crates/agent/src/engine_trials.rs), [engine_promotions.rs](../crates/agent/src/engine_promotions.rs) |
| [benchmark_suites](../crates/common/migrations/20261005151811_benchmark_suites.sql) | `benchmark_suites`, `suite_versions`, `suite_web_fixtures`, `suite_schedules`, `suite_runs`, `suite_run_inputs` | [suites.rs](../crates/agent/src/experiments/suites.rs), [engine_suites.rs](../crates/agent/src/engine_suites.rs), [suite_schedules.rs](../crates/server/src/suite_schedules.rs) |
| [command_tasks](../crates/common/migrations/20261005151812_command_tasks.sql) | `command_tasks`, `command_task_grants`, `command_task_admissions`, `command_invocations`, `command_artifacts`, `command_artifact_pins` | [admission.rs](../crates/server/src/commands/admission.rs), [task/mod.rs](../crates/server/src/commands/task/mod.rs), [artifact/mod.rs](../crates/server/src/commands/artifact/mod.rs) |
| [command_workspaces](../crates/common/migrations/20261005151813_command_workspaces.sql) | `command_workspace_snapshots`, `command_isolated_workspaces`, `command_workspace_diffs`, `command_workspace_integrations`, `command_workspace_integration_files` | [workspace/isolate.rs](../crates/server/src/commands/workspace/isolate.rs), [workspace/journal.rs](../crates/server/src/commands/workspace/journal.rs), [workspace/integrate.rs](../crates/server/src/commands/workspace/integrate.rs) |
| [command_execution](../crates/common/migrations/20261005151814_command_execution.sql) | `command_executions`, `command_execution_inputs`, `command_scripts`, `command_script_calls`, `command_execution_reconciliations`, `command_verifications`, `command_verification_checks` | [store.rs](../crates/server/src/commands/process/store.rs), [script/mod.rs](../crates/server/src/commands/script/mod.rs), [reconciliation.rs](../crates/server/src/commands/reconciliation.rs), [verify/mod.rs](../crates/server/src/commands/verify/mod.rs) |
| [command_journal](../crates/common/migrations/20261005151815_command_journal.sql) | `command_events` | [events.rs](../crates/server/src/commands/events.rs) |
| [project_library](../crates/common/migrations/20261005151816_project_library.sql) | `kg_sources`, `kg_entities`, `kg_relations`, `kg_relation_evidence`, `library_files`, `library_fts` | [src](../crates/knowledge-graph/src), [library](../crates/agent/src/library) |
| [specs](../crates/common/migrations/20261005151817_specs.sql) | `specs`, `spec_revisions`, `issues` | [specs](../crates/agent/src/specs), [workflow_specs.rs](../crates/server/src/orchestration/workflow_specs.rs) |
| [learning](../crates/common/migrations/20261005151818_learning.sql) | `learning_reviews`, `learning_issue_occurrences`, `learning_lessons` | [learning_review_store.rs](../crates/agent/src/learning_review_store.rs), [learning_lessons.rs](../crates/agent/src/learning_lessons.rs) |
| [telegram](../crates/common/migrations/20261005151819_telegram.sql) | `telegram_bot_state`, `telegram_runtime_status`, `telegram_chat_bindings`, `telegram_updates`, `telegram_outbox`, `telegram_group_bindings`, `telegram_pairing_sessions`, `telegram_paired_users`, `telegram_connection_events` | [telegram](../crates/server/src/telegram) |

## Forward migrations

- [Task USD budget](../crates/common/migrations/20261016090000_task_budget_usd.sql): added the optional `tasks.budget_usd`, which let the spend ledger deny a priced call once the Task's planner calls and the Workflows of its phases and batches would exceed it (ADR 0030). A Workflow's own budget was stored as `max_cost_usd` in `works.budget_limits_json`. Superseded by the two migrations below.
- [Remove USD budgets](../crates/common/migrations/20261016120000_remove_usd_budgets.sql): drops `tasks.budget_usd` and removes `max_cost_usd` from stored `works.budget_limits_json` snapshots (ADR 0031). Priced calls were still metered in `spend_ledger` and only the daily caps denied, until the next migration removed both.
- [Remove resource budgets](../crates/common/migrations/20261016130000_remove_resource_budgets.sql): drops `spend_ledger`, `project_limits` and `work_budget_ledger` with their indexes and triggers (ADR 0033). `workflow_attempts` and its child `workflow_script_bindings` are rebuilt without the attempt-to-reservation foreign key; rows, indexes and triggers are preserved. `works.budget_limits_json` keeps its name and now holds the Workflow limits snapshot; old snapshots with removed keys still decode. The attempt limit counts `workflow_attempts`, and a Workflow's cost is summed from its `trace_spans`.
- [Workflow script bindings](../crates/common/migrations/20261015090100_workflow_script_bindings.sql): pins each attempt/stage to an internal command Task, immutable source/input digests, stable request identity, child execution and durable outcome. Unknown effects are reconciled rather than replayed.
- [Script Workflow catalog and batches](../crates/common/migrations/20261015090200_script_workflow_catalog.sql): adds Task selection policy, immutable version approvals, adaptive batches within a phase, and durable PM planning calls. Existing process revisions retain legacy behavior.
- [Validated script workflow attempts](../crates/common/migrations/20261015090000_script_workflow_attempts.sql): adds `workflow_attempts.node_validation_json` to durably store each Script node's validator report beside the exact candidate output. The store only releases a Script output to dependent nodes after checking the persisted report against that candidate.

- [Workflow phase processes](../crates/common/migrations/20261014013000_process_definitions.sql): `process_definitions` points to the current owner-scoped version; append-only `process_revisions` stores each complete definition. [process.rs](../crates/server/src/orchestration/process.rs) validates readable phase guidance, completion criteria and node limits. Updates compare versions in one write transaction. Seeded guides have no fixed nodes; disabling a guide prevents new selection, while existing phases retain their captured definitions.

- [Selected run skills](../crates/common/migrations/20261009100000_run_selected_skills.sql): adds `runtime_runs.selected_skills_json`, defaulting existing runs to an empty selection. Main and Project request admission persist the selected `SKILL.md` instructions, path and SHA-256 hash with the run. Execution reads that captured content rather than a subsequently edited file; public run snapshots expose name/path/hash provenance only. Skill tool loads retain their own content and hash in ordinary tool traces.

- [Workflow names](../crates/common/migrations/20261006043000_workflow_names.sql): preserves existing execution records while updating Workflow identifiers and persisted dispatch metadata.
- [Remove Library pins](../crates/common/migrations/20261006043001_remove_library_pins.sql): drops only `library_pins`. Documents, approved Specs, historical prompt snapshots and command artifact pins remain intact.
- [History search](../crates/common/migrations/20261006120000_history_search.sql): adds `messages_fts`, an external-content FTS5 index over `messages.content`, and backfills existing user and agent-session messages. Insert, content-update and delete triggers maintain it in the same transaction as the authoritative message. Conversation cascades remove indexed messages; rollbacks restore both. The index does not index tool-call arguments, thinking, or rich-content fields. Compaction preserves original user and internal-agent messages; `context_summary` and `context_start_id` select the compact working context. Explicit reset/delete still removes the source rows. [conversation_history](../crates/agent/src/tools/conversation_history.rs) owns scoped reads; the index itself grants no access.

- [Compact message payloads](../crates/common/migrations/20261006143601_compact_message_payloads.sql): adds `messages.rich_content_encoding`. `json` preserves legacy/independent rich content; `plain_text` and `markdown` reconstruct an exact single formatted-text block from `content`; `blocks` stores the block array while deriving its identical fallback from `content`. Migration accepts only known root shapes and exact fallback equality, preserving unknown payloads unchanged. [conversation_storage.rs](../crates/agent/src/conversation_storage.rs) encodes writes and restores the full public `RichContent` on reads. Missing rich content stays distinct from an empty block array. Writers changing content must keep its presentation encoding/payload consistent.
- [History index writes](../crates/common/migrations/20261006143602_history_index_writes.sql): skips FTS maintenance when both content and rowid are unchanged, and merges existing FTS segments once on upgrade. Actual edits, deletions and transaction rollbacks retain the existing atomic trigger contract.

The presentation migration frees pages for SQLite to reuse. It does not run a
blocking `VACUUM` or promise to shrink an existing database file immediately.
New rows use the compact representation directly. Message text, tool-call data,
thinking and custom presentation blocks remain available through the same APIs.

Message mutation transactions acquire the writer with `BEGIN IMMEDIATE` before
preparing statements. FTS5 may read its shadow tables during statement preparation;
starting with a deferred transaction can otherwise create a read snapshot that
cannot be upgraded after a concurrent commit. This applies to message persistence,
turn completion, reset, conversation deletion and Project request admission.

- [Shared Project agent sessions](../crates/common/migrations/20261007090000_shared_project_agent_sessions.sql): separates shared `agent_id` from Project `session_id` in PM and member assignments, backfills existing transcript identities, and adds inbox `queue_key` and runtime Project session bindings. Uniqueness applies to a Project/session rather than claiming global ownership of a definition.
- [Project Main coordinator](../crates/common/migrations/20261008100000_project_main_coordinator.sql): persists the origin delivery session, model selection and optional thinking overrides for queued Project requests, permits direct Main-managed specialist memberships, and retires only legacy PM assignments with no active `project_pm` run. Existing PM assignments with active runs remain recoverable; retired PM rows are removed only after their specialists are detached, so specialist sessions and transcripts remain intact.
- [Workflow templates](../crates/common/migrations/20261007130002_workflow_templates.sql): adds `workflow_templates`, immutable `workflow_template_versions`, `workflow_template_call_receipts` and `workflow_template_run_bindings`. Scoped save receipts reject changed retry payloads; run bindings retain the selected version across crash recovery. [workflow_templates.rs](../crates/server/src/orchestration/workflow_templates.rs) owns their reads and writes.

- [Project result synthesis](../crates/common/migrations/20261008160000_project_result_synthesis.sql): adds `project_result_synthesis`, a durable internal completion queue keyed by Project run. A Main synthesis run is admitted atomically with its queue binding, then enters the originating conversation's normal lane. Its final answer and `project_result_messages` receipt commit together. Existing receipts are not replayed; background Project results remain in their dedicated background conversation.

## Tasks and phase execution

[Task processing](../crates/common/migrations/20261014013100_tasks.sql) adds `tasks`, `task_command_receipts`, `task_phases` and `task_planner_calls`. A Task stores the request, original completion criteria, Project and lifecycle. Command identities reject changed replay payloads. Phase rows freeze the selected process revision, available catalog, planner input, generated graph and child execution identity. Planner calls persist before model dispatch. Interrupted calls require an explicit resume; recovery does not silently repeat them.

The controller runs generated graphs through the existing dispatcher, with a phase limit. Nothing caps its cost; Workflow cost is read from trace spans (ADR 0033). Completion requires exact source quotes from verified child executions for each original Task criterion. Cancellation and graph admission share the SQLite writer transaction so cancelled Tasks cannot start a later phase. Bound executions cannot be revised or deleted, preserving their evidence. Active Tasks prevent Project deletion; terminal Tasks retain the historical Project identifier after deletion.

## Usage audit

The table audit follows production SQL readers and writers to registered routes, CLI commands, agent tools, engine execution, startup recovery and background jobs. Trigger writes, foreign keys, FTS and configured features are included. All 112 current tables have production use; no unused table was confirmed.

- `command_events` is appended by command lifecycle triggers and read by the command event feed.
- `telegram_connection_events` is appended when Telegram runtime state changes and read by channel metrics.
- `library_fts` is the active FTS5 search index. SQLite manages its shadow tables.
- `messages_fts` indexes stored history for ranked conversation and agent-session recall. Original text stays in `messages`; the FTS shadow tables are derived and rebuildable.
- `tool_metrics_effective` combines `tool_invocations` with `tool_logs`; the chat engine still writes tool logs.
- `trial_applies` records Trial workspace application. It has an active production writer, but no production reader was found; the current role of the persisted report needs clarification before removal.
- Receipt, pin and delivery tables support replay, retention or recovery even when their use is infrequent.

[`schema_baseline`](../crates/cli/tests/it/schema_baseline.rs) exercises fresh creation, reopen, completion of a partial baseline, legacy backup and refusal of a newer schema through the recovery CLI. It writes repeatable evidence to `target/tmp/schema_baseline.json`.

## Historical migration byte compatibility

A local pre-commit application of `20261007090000_shared_project_agent_sessions.sql` contained one additional trailing LF. Its SHA384 checksum is `5b7ebf23038922843de0a3f4ddf984cabb5bc24b3a54dba7e0e9ca90b28a8a58d6969a295b497a8e77dbbfc327190a26`. The migration owner reconstructs those exact historical bytes only when this version already has that recorded checksum and the reconstructed checksum matches. It runs normal SQLx validation with the historical SQL/checksum pair; migration files and database metadata stay unchanged. Fresh databases use canonical migrations. Other whitespace variants, SQL edits, dirty migrations and unknown versions retain normal refusal behavior.

## Workflow deletion

Operator deletion is version-checked and records a `deleted` tombstone in
`works.reason`; idle drafts become cancelled. Executions bound to Task phases cannot be deleted. Only idle drafts and terminal
Workflows with no running/unknown attempts can be deleted. The same transaction removes `project_workflows` and
`work_project_context` bindings. Workflow reads, lists and command replay
exclude tombstones. Revisions, attempts, receipts and events remain
for durable audit; existing chat messages and files created by steps are not
deleted. No table or foreign-key change is required.
