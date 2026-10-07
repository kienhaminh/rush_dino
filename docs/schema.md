# Database schema

The shared SQLite baseline contains 100 application tables in 20 feature migrations. SQLx applies the flat migration directory in timestamp order. Each file owns the feature's tables, indexes, triggers, views and seed rows.

[`db::open_and_migrate`](../crates/common/src/db.rs) creates or resumes the baseline. Databases older than its first version are backed up and rebuilt; unknown versions at or after it fail validation without a reset.

| Feature migration | Tables | Production owners |
| --- | --- | --- |
| [projects](../crates/common/migrations/20261005151800_projects.sql) | `projects`, `project_folders`, `project_limits` | [projects.rs](../crates/server/src/routes/projects.rs), [project_limits.rs](../crates/server/src/routes/project_limits.rs) |
| [conversations](../crates/common/migrations/20261005151801_conversations.sql) | `conversations`, `messages` | [conversation.rs](../crates/agent/src/conversation.rs), [conversations.rs](../crates/server/src/routes/conversations.rs) |
| [runtime](../crates/common/migrations/20261005151802_runtime.sql) | `runtime_runs`, `runtime_run_events`, `runtime_logs`, `runtime_run_projects` | [store.rs](../crates/agent/src/runtime/store.rs), [runtime_log_store.rs](../crates/server/src/runtime_log_store.rs) |
| [collaboration](../crates/common/migrations/20261005151803_collaboration.sql) | `agent_messages`, `project_pm`, `project_team_members`, `project_requests`, `project_result_messages` | [project_requests.rs](../crates/agent/src/project_requests.rs), [project_team.rs](../crates/agent/src/project_team.rs), [inbox_dispatcher.rs](../crates/agent/src/inbox_dispatcher.rs) |
| [scheduling](../crates/common/migrations/20261005151804_scheduling.sql) | `cron_jobs`, `cron_job_runs` | [cron_manager.rs](../crates/agent/src/cron_manager.rs), [cron_runtime.rs](../crates/server/src/cron_runtime.rs) |
| [operator_controls](../crates/common/migrations/20261005151805_operator_controls.sql) | `kill_switch`, `auto_pause` | [kill_switch.rs](../crates/agent/src/safety/kill_switch.rs), [auto_pause.rs](../crates/agent/src/safety/auto_pause.rs) |
| [prompt_epochs](../crates/common/migrations/20261005151806_prompt_epochs.sql) | `prompt_epochs`, `conversation_epochs`, `conversation_epoch_history`, `plan_run_epochs`, `epoch_retention_state` | [store.rs](../crates/agent/src/epoch/store.rs), [retention.rs](../crates/agent/src/epoch/retention.rs) |
| [plans](../crates/common/migrations/20261005151807_plans.sql) | `operator`, `works`, `work_command_receipts`, `work_events`, `work_budget_ledger`, `workflow_revisions`, `workflow_attempts`, `workflow_result_messages`, `project_workflows`, `work_project_context` | [orchestration.rs](../crates/server/src/orchestration.rs), [plan_store](../crates/server/src/orchestration/plan_store) |
| [usage](../crates/common/migrations/20261005151808_usage.sql) | `usage_metrics`, `spend_ledger`, `service_usage`, `subscription_quota_cache` | [ledger.rs](../crates/agent/src/spend/ledger.rs), [usage_metrics_store.rs](../crates/agent/src/usage_metrics_store.rs), [service_usage.rs](../crates/common/src/service_usage.rs), [metrics_subscriptions.rs](../crates/server/src/routes/metrics_subscriptions.rs) |
| [observability](../crates/common/migrations/20261005151809_observability.sql) | `trace_spans`, `trace_message_links`, `trace_daily_aggregates`, `trace_purpose_rollups`, `tool_logs`, `tool_invocations` | [tracing](../crates/agent/src/tracing), [tool_call_metrics.rs](../crates/agent/src/tool_call_metrics.rs), [conversation.rs](../crates/agent/src/conversation.rs), [metrics.rs](../crates/server/src/routes/metrics.rs) |
| [experiments](../crates/common/migrations/20261005151810_experiments.sql) | `experiments`, `variants`, `experiment_variants`, `experiment_inputs`, `trials`, `trial_web_cache`, `trial_applies`, `trial_verdicts`, `trial_judgements`, `variant_promotions` | [experiments](../crates/agent/src/experiments), [engine_trials.rs](../crates/agent/src/engine_trials.rs), [engine_promotions.rs](../crates/agent/src/engine_promotions.rs) |
| [benchmark_suites](../crates/common/migrations/20261005151811_benchmark_suites.sql) | `benchmark_suites`, `suite_versions`, `suite_web_fixtures`, `suite_schedules`, `suite_runs`, `suite_run_inputs` | [suites.rs](../crates/agent/src/experiments/suites.rs), [engine_suites.rs](../crates/agent/src/engine_suites.rs), [suite_schedules.rs](../crates/server/src/suite_schedules.rs) |
| [command_tasks](../crates/common/migrations/20261005151812_command_tasks.sql) | `command_tasks`, `command_task_grants`, `command_task_admissions`, `command_invocations`, `command_artifacts`, `command_artifact_pins` | [admission.rs](../crates/server/src/commands/admission.rs), [tasks.rs](../crates/server/src/commands/tasks.rs), [artifact_store.rs](../crates/server/src/commands/artifact_store.rs) |
| [command_workspaces](../crates/common/migrations/20261005151813_command_workspaces.sql) | `command_workspace_snapshots`, `command_isolated_workspaces`, `command_workspace_diffs`, `command_workspace_integrations`, `command_workspace_integration_files` | [workspace_isolate.rs](../crates/server/src/commands/workspace_isolate.rs), [workspace_journal.rs](../crates/server/src/commands/workspace_journal.rs), [workspace_integrate.rs](../crates/server/src/commands/workspace_integrate.rs) |
| [command_execution](../crates/common/migrations/20261005151814_command_execution.sql) | `command_executions`, `command_execution_inputs`, `command_scripts`, `command_script_calls`, `command_execution_reconciliations`, `command_verifications`, `command_verification_checks` | [store.rs](../crates/server/src/commands/process/store.rs), [scripts.rs](../crates/server/src/commands/scripts.rs), [reconciliation.rs](../crates/server/src/commands/reconciliation.rs), [verification.rs](../crates/server/src/commands/verification.rs) |
| [command_journal](../crates/common/migrations/20261005151815_command_journal.sql) | `command_events` | [events.rs](../crates/server/src/commands/events.rs) |
| [project_library](../crates/common/migrations/20261005151816_project_library.sql) | `kg_sources`, `kg_entities`, `kg_relations`, `kg_relation_evidence`, `library_files`, `library_fts`, `library_pins` | [src](../crates/knowledge-graph/src), [library](../crates/agent/src/library) |
| [specs](../crates/common/migrations/20261005151817_specs.sql) | `specs`, `spec_revisions`, `issues` | [specs](../crates/agent/src/specs), [plan_specs.rs](../crates/server/src/orchestration/plan_specs.rs) |
| [learning](../crates/common/migrations/20261005151818_learning.sql) | `learning_reviews`, `learning_issue_occurrences`, `learning_lessons` | [learning_review_store.rs](../crates/agent/src/learning_review_store.rs), [learning_lessons.rs](../crates/agent/src/learning_lessons.rs) |
| [telegram](../crates/common/migrations/20261005151819_telegram.sql) | `telegram_bot_state`, `telegram_runtime_status`, `telegram_chat_bindings`, `telegram_updates`, `telegram_outbox`, `telegram_group_bindings`, `telegram_pairing_sessions`, `telegram_paired_users`, `telegram_connection_events` | [telegram](../crates/server/src/telegram) |

## Forward migrations

- [History search](../crates/common/migrations/20261006120000_history_search.sql): adds `messages_fts`, an external-content FTS5 index over `messages.content`, and backfills existing user and agent-session messages. Insert, content-update and delete triggers maintain it in the same transaction as the authoritative message. Conversation cascades remove indexed messages; rollbacks restore both. The index does not index tool-call arguments, thinking, or rich-content fields. Compaction and explicit reset/delete can remove source rows; the index follows those deletions. [conversation_history](../crates/agent/src/tools/conversation_history.rs) owns scoped reads; the index itself grants no access.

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
reset, conversation deletion and Project request admission.

## Usage audit

The table audit follows production SQL readers and writers to registered routes, CLI commands, agent tools, engine execution, startup recovery and background jobs. Trigger writes, foreign keys, FTS and configured features are included. All 100 listed tables have production use; no unused table was confirmed.

- `command_events` is appended by command lifecycle triggers and read by the command event feed.
- `telegram_connection_events` is appended when Telegram runtime state changes and read by channel metrics.
- `library_fts` is the Library FTS5 search index. SQLite manages its shadow tables.
- `messages_fts` is the derived history index; authoritative text remains in `messages`.
- `tool_metrics_effective` combines `tool_invocations` with `tool_logs`; the chat engine still writes tool logs.
- `trial_applies` records Trial workspace application. It has an active production writer, but no production reader was found; the current role of the persisted report needs clarification before removal.
- Receipt, pin and delivery tables support replay, retention or recovery even when their use is infrequent.

[`schema_baseline`](../crates/cli/tests/it/schema_baseline.rs) exercises fresh creation, reopen, completion of a partial baseline, legacy backup and refusal of a newer schema through the recovery CLI. It writes repeatable evidence to `target/tmp/schema_baseline.json`.
