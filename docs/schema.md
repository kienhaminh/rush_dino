# Database schema

SQLx applies the flat directory `crates/common/migrations/` in timestamp order. Each file owns its feature's tables, indexes, triggers, views and seed rows. [`db::open_and_migrate`](../crates/common/src/db.rs) creates or resumes the baseline: a database older than its first version is backed up and rebuilt; an unknown version at or after it fails validation without a reset.

## Changing the schema

1. Add `crates/common/migrations/<UTC YYYYMMDDHHMMSS>_description.sql`. A merged migration stays byte-for-byte as it is.
2. Describe it in the domain doc below that owns its tables: what it adds or drops, the contract it enforces, and the code that owns the tables.
3. When it adds or drops a baseline table, update the table below.

Done when every file in `crates/common/migrations/` is linked from exactly one doc: this table for the baseline, or one domain doc.

## Domain docs

- **Dreaming**, Observations, Memory and Guidance records, approval gate, Library marks, `main_questions`, pinned instructions, removed Learning and feedback capture: [schema/dreaming.md](schema/dreaming.md)
- **Workflows**, Tasks and phases, templates, script attempts, budgets, deletion: [schema/workflows.md](schema/workflows.md)
- **Runnable environments**: [schema/environments.md](schema/environments.md)
- **Messages** and runs: history search, rich-content encoding, panel state, run summaries and skills, session lineage: [schema/conversations.md](schema/conversations.md)
- **Projects**: agent sessions, Main coordinator, result synthesis, Library pins: [schema/projects.md](schema/projects.md)
- **Studios** and Studio sessions: [schema/studios.md](schema/studios.md)
- **Migration machinery**: historical checksum compatibility, the `schema_baseline` test: [schema/migrations.md](schema/migrations.md)

## Baseline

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
| [learning](../crates/common/migrations/20261005151818_learning.sql) | ~~`learning_reviews`~~, ~~`learning_issue_occurrences`~~, ~~`learning_lessons`~~ (dropped) | none |
| [telegram](../crates/common/migrations/20261005151819_telegram.sql) | `telegram_bot_state`, `telegram_runtime_status`, `telegram_chat_bindings`, `telegram_updates`, `telegram_outbox`, `telegram_group_bindings`, `telegram_pairing_sessions`, `telegram_paired_users`, `telegram_connection_events` | [telegram](../crates/server/src/telegram) |

Tables whose writer is not a route or tool:

- `command_events` is appended by command lifecycle triggers and read by the command event feed.
- `telegram_connection_events` is appended when Telegram runtime state changes and read by channel metrics.
- `library_fts` and `messages_fts` are FTS5 indexes; SQLite manages their shadow tables, which are derived and rebuildable.
- `tool_metrics_effective` combines `tool_invocations` with `tool_logs`; the chat engine still writes tool logs.
- Receipt, pin and delivery tables support replay, retention or recovery even when their use is infrequent.
