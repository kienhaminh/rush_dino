# Test ownership and consolidation

RushDino tests protect observable contracts through a small set of logical module interfaces. Prefer fewer independent scenarios with stronger assertions and reusable setup. Test-function count and lines executed are diagnostic measures, not success criteria.

## Logical modules

This is the ownership map for test design and incremental deepening. Some responsibilities currently span several implementations; the map does not claim that they already expose one unified interface. Deepen one operation at a time when duplicated caller policy provides evidence for it. Keep independent lifecycles separate.

Test names below are discovery starting points under `crates/server/tests/it/` unless a crate is named. They are not a certification that every listed contract is covered.

| Logical module | Interface and owned contracts | Production owners | Existing proof to inspect |
| --- | --- | --- | --- |
| Run lifecycle | Submit, observe, cancel and complete a run; ordering, scope, terminal persistence and result delivery | Agent `runtime/`, `engine_chat.rs`, `conversation_completion.rs`, `react_loop/` | `system_smoke`, `background_scope`, `delegate_failures` |
| Tool invocation | Discover and invoke capabilities; argument/result contracts, effect ordering and tool failure handling | Agent `tool_registry.rs`, `tool_dispatch.rs`, `tools/`; server `mcp_manager.rs` | `tool_call_order`, `tool_call_ids`, `tool_discovery`, `mcp_tool_failures`, `web_search_failures` |
| Admission and model choice | Resolve one execution choice and admit or refuse work; correct provider, caps, reservations and refusal without lost work | Agent `background_model.rs`, `spend/`, `safety/`; server `provider_runtime.rs`, `background_choice.rs` | `background_model_choice`, `model_routing`, `per_run_models`, `spend_cap`, `project_caps`, `kill_switch` |
| Durable orchestration and collaboration | Manage Project teams; schedule, claim, execute and reconcile work; ownership, dependencies, retries and no replay of completed effects | Server `orchestration/`; agent `project_team.rs`, `team_ops.rs`, `project_requests.rs`, `cron_runs/`, `inbox_dispatcher.rs`, `inbox_project.rs` | `agent_team`, `team_management`, `project_pm`, `workflow_run_admission_epoch`, `cron_reconcile`, `cron_tool_auto_pause` |
| Command tasks and confined execution | Admit and settle command tasks; launch, observe, stop and recover processes/scripts under task authority; confinement, journals and cleanup | `crates/security`, `crates/supervisor`; server `commands/`, `coding_agents/` | `bash_sandbox`, `dangerous_commands`; CLI `contained_process`, `execution_recovery`, `task_admission`, `verified_checks`, `workspace_integrate` |
| Knowledge and specifications | Register, retain and query material; project isolation, indexing, immutable approvals and revision binding | Agent `library/`, `specs/`, `project_context.rs`, `project_scope.rs`, `memory.rs`, `memory_bootstrap.rs`; `crates/knowledge-graph`; server `project_store.rs`, `knowledge_graph_bridge.rs` | `brain`, `jev_memory`, `project_library`, `project_library_uploads`, `project_specs`, `project_workflow_specs`, `project_context` |
| Learning and experiments | Capture an Epoch, run an isolated Trial, evaluate and promote results; reproducibility and safe application | Agent `epoch/`, `experiments/`, `workspace_fork/`, `learning_*.rs` | `prompt_epochs`, `experiment_trials`, `trial_workspace`, `variant_promotion`, `system_learning` |
| Provider and identity integration | Authenticate and exchange provider requests/responses; protocol compatibility, streaming, usage and refresh | `crates/providers`, `crates/auth`; server provider/OAuth routes | `provider_errors`, `oauth_refresh`, `openrouter_oauth`; provider/auth crate tests |
| Operator and channel delivery | Deliver commands, questions and results across desktop, HTTP, WebSocket, CLI and Telegram; authorization, encoding and channel lifecycle | `macos/`, server `routes/`, `ws.rs`, `telegram/`; CLI commands | `ws_chat_overrides`, `telegram_gateway`, `telegram_feedback`; Swift tests and app smoke |
| Persistence and bootstrap | Open, migrate and recover runtime state; schema compatibility, configuration and restart behavior | Common `db.rs`, `migrations/`, `config/`; server `startup.rs` | CLI `schema_baseline`, `legacy_config`, `machine_health` |
| Execution evidence | Record and query traces, usage and quality metrics; attribution, aggregation and retention | Agent `tracing/`, `tool_call_metrics.rs`; server trace/metrics routes and retention jobs | `trace_analytics`, `trace_background`, `trace_rollups`, `metrics_compare`, `tool_quality` |

Cross-module scenarios have one primary owner: the module responsible for the observable outcome. Other modules refer to that proof. Keep an additional adapter scenario only for a distinct risk such as serialization, authorization, disconnect handling or platform behavior. For example, an HTTP spend refusal does not establish that cron chooses the same provider before admission.

## Choose the proof

1. Write the observable contract and credible failure before changing implementation. Search the owner's existing tests and fixtures.
2. Reuse an existing scenario if it would fail for that regression. Otherwise extend its assertions or add a named table case for a distinct input class. Count table cases as scenarios when assessing cost.
3. Prefer E2E proof for composed behavior. Use real persistence, queues and confinement where those are the contract; control true external services at their transport seam. A mock must not supply the state transition being asserted.
4. Use isolated proof only for an independent contract that composition cannot exercise precisely or economically. Record failure modes and write isolated tests before implementation, as required by [coding standards](../CODING_STANDARDS.md#testing).
5. Keep scenarios independently repeatable. Do not build one giant journey that hides later failures behind an early failure. Shared fixtures reduce setup duplication without sharing mutable scenario state.

Cover relevant transitions: success, refusal before effects, partial failure, cancellation and recovery. These are risk prompts, not five mandatory tests for every feature. Security, migrations and protocol compatibility may justify many independent cases even when they execute the same lines.

## Audit and review

Before each test change, record a compact evidence table in the change description or audit artifact:

| Contract / credible regression | Primary test and scenario | Decision and distinct value | Verification evidence |
| --- | --- | --- | --- |
| Concrete observable failure | Exact file and test name | Reuse, extend, add, retain or remove; explain overlap | Command, result and artifact; negative control when applicable |

For a consolidation batch:

1. Choose one logical module. Read its complete tests, implementation, callers, fixtures, history and CI routing. Record baseline scenario count, runtime, failures and platform exclusions.
2. Map each scenario to contracts and credible failures. Group overlapping proof, then choose the least costly reliable primary proof. Similar test names and overlapping execution are only discovery hints.
3. Before removal, name the retained scenario that detects every independent failure the candidate detects. Where uncertain, keep it. Verify a representative regression by reverting the fix in an isolated checkout or temporarily injecting the relevant defect; confirm the retained proof fails for the intended reason. Never leave the defect in the integration checkout.
4. Consolidate one coherent group. Remove test-only production seams only after checking all callers. Do not drop distinct security, recovery, platform or wire-format cases merely because a happy-path E2E test passes.
5. Run focused proof, then the required repository gates. Save the mapping, commands, results and E2E artifacts together. Report scenarios added/removed, runtime, contracts retained or improved and unverified risks.

Review checks the evidence rather than rewarding net-negative test counts. A new scenario without distinct value or a deletion without retained proof is not ready. Existing flaky tests require diagnosis; flakiness is not evidence of redundancy. See [known gaps](tech-debt.md).

## Coverage and acceptance

Behavior coverage is the reviewed set of relevant contracts and failure modes with meaningful proof. Keep uncovered rows visible; do not shrink the denominator to improve a score. The table is a review mechanism, not an automated proof of completeness.

Line and branch coverage help locate unexercised implementation. They do not establish assertion strength or prove duplication. Compare measurements only for the same module scope, platform, features and instrumentation; label unsupported or excluded paths. Never claim a numerical coverage improvement without a measured baseline and repeatable report.

Accept a consolidation when all independent contracts retain proof, known regressions remain detectable, required checks pass, and maintenance or execution cost falls. Use targeted negative controls to check assertion strength. Do not set a global test-count quota or require 100% line coverage.

The repository currently has no coverage measurement gate. Until a reproducible Rust/Swift measurement workflow is selected and validated, report behavior coverage and actual checks separately from numerical coverage. Test execution commands and CI requirements remain in [AGENTS.md](../AGENTS.md#build-and-verify).
